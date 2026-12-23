//! The interactive user's clipboard (ADR 0060): text, and formatted text as Windows' "HTML Format" beside it (M2),
//! both bounded. What a viewer may do is set by the person
//! at this computer in the host window (Off, Button only or Automatic), kept in `clipboard-mode.txt` beside the other
//! local settings and read afresh, so a change applies to the session in progress.
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
            IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
};

const CF_UNICODETEXT: u32 = 13;
/// UTF-16 units sent back at most; more is cut and reported as truncated.
pub const MAX_UNITS: usize = 16 * 1024;
/// Characters a viewer may write in one message.
pub const MAX_WRITE_CHARS: usize = 8_000;

pub struct ClipboardText {
    pub text: String,
    pub truncated: bool,
    /// The same content as formatted text (an HTML fragment), when the program that copied it offered one and it fits.
    pub html: Option<String>,
}

/// Bytes of formatted text sent or accepted at most; larger formatting is left out and the plain text still goes.
pub const MAX_HTML_BYTES: usize = 24 * 1024;

/// Windows' "HTML Format": a header with byte offsets, then a document whose fragment is the copied content.
pub fn html_document(fragment: &str) -> Vec<u8> {
    // Every offset is written with ten digits, so the header's length does not depend on them.
    let header_length = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n".len();
    let before = "<html><body>\r\n<!--StartFragment-->";
    let after = "<!--EndFragment-->\r\n</body>\r\n</html>";
    let start_html = header_length;
    let start_fragment = start_html + before.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + after.len();
    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    let mut out = Vec::with_capacity(end_html);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(before.as_bytes());
    out.extend_from_slice(fragment.as_bytes());
    out.extend_from_slice(after.as_bytes());
    out
}

/// The copied fragment from Windows' "HTML Format", or None if the header or its offsets do not hold up.
pub fn html_fragment(document: &[u8]) -> Option<String> {
    let header_end = document.len().min(512);
    let header = std::str::from_utf8(&document[..header_end])
        .ok()
        .or_else(|| {
            // The header is ASCII; a cut inside a later UTF-8 character is fine.
            let valid = std::str::from_utf8(&document[..header_end])
                .err()?
                .valid_up_to();
            std::str::from_utf8(&document[..valid]).ok()
        })?;
    let offset = |name: &str| -> Option<usize> {
        let at = header.find(name)? + name.len();
        let digits: String = header[at..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    let start = offset("StartFragment:")?;
    let end = offset("EndFragment:")?;
    if start > end || end > document.len() {
        return None;
    }
    String::from_utf8(document[start..end].to_vec()).ok()
}

/// What the person at this computer allows (ADR 0060).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nothing is read or written for a viewer.
    Off,
    /// Text moves only when the viewer presses a button. The default.
    Button,
    /// Copied text moves both ways while a viewer is connected.
    Auto,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Button => "button",
            Self::Auto => "auto",
        }
    }
}

/// The mode a settings file's text means. Anything missing or unknown is the safe default, Button only.
pub fn mode_from(text: Option<&str>) -> Mode {
    match text.map(|text| text.trim().to_ascii_lowercase()).as_deref() {
        Some("off") => Mode::Off,
        Some("auto") => Mode::Auto,
        _ => Mode::Button,
    }
}

fn settings_folder() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(std::path::PathBuf::from(base).join("BeaconRemote"))
}

/// Set by the owner's feature relay (ADR 0068) when the owner's one-time setup allowed tools for their own trusted
/// account: the default Button then means Automatic for that connection. An explicit Off is never overridden.
pub static OWNER_AUTOMATIC: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The current mode: the settings file (looked up at most twice a second), with the owner's own default.
pub fn mode() -> Mode {
    effective(
        file_mode(),
        OWNER_AUTOMATIC.load(std::sync::atomic::Ordering::Acquire),
    )
}
/// The owner's own default only turns the default Button into Automatic; Off and Automatic stay as chosen.
fn effective(chosen: Mode, owner_automatic: bool) -> Mode {
    match chosen {
        Mode::Button if owner_automatic => Mode::Auto,
        mode => mode,
    }
}
fn file_mode() -> Mode {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(Instant, Mode)>> = Mutex::new(None);
    let Ok(mut cache) = CACHE.lock() else {
        return Mode::Button;
    };
    if let Some((at, mode)) = *cache {
        if at.elapsed() < Duration::from_millis(500) {
            return mode;
        }
    }
    let text = settings_folder()
        .and_then(|folder| std::fs::read_to_string(folder.join("clipboard-mode.txt")).ok());
    let mode = mode_from(text.as_deref());
    *cache = Some((Instant::now(), mode));
    mode
}

/// Records that a viewer set the clipboard, for the host window to show (time only, never the text).
pub fn note_write() {
    let Some(folder) = settings_folder() else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let _ = std::fs::create_dir_all(&folder);
    let _ = std::fs::write(folder.join("clipboard-last-write.txt"), now.to_string());
}

/// Changes whenever the clipboard's content changes, whoever changed it.
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn open() -> bool {
    for _ in 0..5 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

/// Whether the program that set the clipboard marked it as not for monitoring or history, as password managers do.
/// Automatic sharing skips such text; a button press still works because a person chose it.
pub fn protected() -> bool {
    if !open() {
        return false;
    }
    let excluded = unsafe {
        let exclude = format("ExcludeClipboardContentFromMonitorProcessing");
        let history = format("CanIncludeInClipboardHistory");
        let mut excluded = IsClipboardFormatAvailable(exclude) != 0;
        if !excluded && IsClipboardFormatAvailable(history) != 0 {
            let handle = GetClipboardData(history);
            if !handle.is_null() {
                let global = handle as HGLOBAL;
                if GlobalSize(global) >= 4 {
                    let pointer = GlobalLock(global) as *const u32;
                    if !pointer.is_null() {
                        excluded = *pointer == 0;
                        GlobalUnlock(global);
                    }
                }
            }
        }
        excluded
    };
    unsafe {
        CloseClipboard();
    }
    excluded
}

pub fn read_text() -> Option<ClipboardText> {
    unsafe {
        // Another program may hold the clipboard for a moment; try briefly, never block.
        if !open() {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if handle.is_null() {
            None
        } else {
            let global = handle as HGLOBAL;
            let size = GlobalSize(global) / 2;
            let pointer = GlobalLock(global) as *const u16;
            if pointer.is_null() {
                None
            } else {
                let mut units = std::slice::from_raw_parts(pointer, size).to_vec();
                GlobalUnlock(global);
                if let Some(end) = units.iter().position(|&unit| unit == 0) {
                    units.truncate(end);
                }
                let truncated = units.len() > MAX_UNITS;
                units.truncate(MAX_UNITS);
                // A cut inside a surrogate pair becomes a replacement character, never invalid text.
                Some(ClipboardText {
                    text: String::from_utf16_lossy(&units),
                    truncated,
                    html: None,
                })
            }
        };
        let mut result = result;
        // The formatted version, when there is one and it fits (never more than `MAX_HTML_BYTES`).
        if let Some(clip) = result.as_mut() {
            clip.html = read_html_locked();
        }
        CloseClipboard();
        result
    }
}

/// Reads "HTML Format" while the clipboard is open.
unsafe fn read_html_locked() -> Option<String> {
    let handle = unsafe { GetClipboardData(format("HTML Format")) };
    if handle.is_null() {
        return None;
    }
    let global = handle as HGLOBAL;
    let size = unsafe { GlobalSize(global) };
    // A document far larger than the fragment we would send is not worth copying.
    if size == 0 || size > 4 * MAX_HTML_BYTES + 4096 {
        return None;
    }
    let pointer = unsafe { GlobalLock(global) } as *const u8;
    if pointer.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, size) }.to_vec();
    unsafe { GlobalUnlock(global) };
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    html_fragment(&bytes[..end])
        .filter(|fragment| !fragment.is_empty() && fragment.len() <= MAX_HTML_BYTES)
}

/// Global memory holding these bytes, for the clipboard to own once set.
unsafe fn global_with(bytes: &[u8]) -> Option<HGLOBAL> {
    let global = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if global.is_null() {
        return None;
    }
    let pointer = unsafe { GlobalLock(global) } as *mut u8;
    if pointer.is_null() {
        unsafe { GlobalFree(global) };
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        GlobalUnlock(global);
    }
    Some(global)
}

/// Replaces the clipboard with this text and, when given, the same content formatted (an HTML fragment). The caller
/// has already checked the mode, the approval and both lengths.
pub fn write_text_html(text: &str, html: Option<&str>) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * 2;
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if global.is_null() {
            return false;
        }
        let pointer = GlobalLock(global) as *mut u16;
        if pointer.is_null() {
            GlobalFree(global);
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), pointer, units.len());
        GlobalUnlock(global);
        if !open() {
            GlobalFree(global);
            return false;
        }
        EmptyClipboard();
        // On success the clipboard owns the memory; on failure it is still ours to free.
        let set = SetClipboardData(CF_UNICODETEXT, global as _);
        let ok = !set.is_null();
        if !ok {
            GlobalFree(global);
        }
        // The formatted version is extra: if it cannot be set, the plain text still is.
        if ok {
            if let Some(fragment) = html.filter(|fragment| fragment.len() <= MAX_HTML_BYTES) {
                let mut document = html_document(fragment);
                document.push(0);
                if let Some(formatted) = global_with(&document) {
                    if SetClipboardData(format("HTML Format"), formatted as _).is_null() {
                        GlobalFree(formatted);
                    }
                }
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatted_text_round_trips_through_windows_html_format() {
        let fragment = "<b>Bold</b> and <i>ünïcödé</i> 🙂";
        let document = html_document(fragment);
        let text = String::from_utf8(document.clone()).unwrap();
        assert!(text.starts_with("Version:0.9\r\nStartHTML:"));
        assert_eq!(html_fragment(&document).as_deref(), Some(fragment));
        // The offsets point at the fragment exactly.
        let start: usize = text
            ["Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:".len()..]
            [..10]
            .parse()
            .unwrap();
        assert!(text[start..].starts_with("<b>Bold</b>"));
    }
    #[test]
    fn a_broken_html_header_gives_no_fragment() {
        assert_eq!(
            html_fragment(b"Version:0.9\r\nStartFragment:0000000050\r\nEndFragment:0000000010\r\n"),
            None
        );
        assert_eq!(
            html_fragment(b"Version:0.9\r\nStartFragment:0000000000\r\nEndFragment:0000999999\r\n"),
            None
        );
        assert_eq!(html_fragment(b"no header at all"), None);
        // A fragment as another program writes it (Chrome's own header, different spacing).
        let chrome = b"Version:0.9\r\nStartHTML:0000000105\r\nEndHTML:0000000155\r\nStartFragment:0000000141\r\nEndFragment:0000000146\r\n<html><body>\r\n<!--StartFragment-->hello<!--EndFragment-->\r\n</body>\r\n</html>";
        let start = std::str::from_utf8(chrome).unwrap().find("hello").unwrap();
        let fixed = std::str::from_utf8(chrome)
            .unwrap()
            .replace("0000000141", &format!("{start:010}"))
            .replace("0000000146", &format!("{:010}", start + 5));
        assert_eq!(html_fragment(fixed.as_bytes()).as_deref(), Some("hello"));
    }

    #[test]
    fn an_unknown_or_missing_setting_is_button_only() {
        assert_eq!(mode_from(None), Mode::Button);
        assert_eq!(mode_from(Some("")), Mode::Button);
        assert_eq!(mode_from(Some("whatever")), Mode::Button);
        assert_eq!(mode_from(Some(" OFF \r\n")), Mode::Off);
        assert_eq!(mode_from(Some("Auto")), Mode::Auto);
        assert_eq!(mode_from(Some("button")), Mode::Button);
    }
    #[test]
    fn the_owners_own_connection_copies_automatically_unless_they_chose_off() {
        assert_eq!(effective(Mode::Button, true), Mode::Auto);
        assert_eq!(effective(Mode::Off, true), Mode::Off);
        assert_eq!(effective(Mode::Auto, true), Mode::Auto);
        assert_eq!(effective(Mode::Button, false), Mode::Button);
    }

    #[test]
    fn modes_have_stable_wire_names() {
        assert_eq!(Mode::Off.as_str(), "off");
        assert_eq!(Mode::Button.as_str(), "button");
        assert_eq!(Mode::Auto.as_str(), "auto");
    }
}
