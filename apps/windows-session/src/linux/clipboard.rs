//! Copied text, handed over when the viewer asks for it and has control (as "Button only" on Windows). Nothing is sent
//! by itself, and nothing is written: the viewer's own text is typed.
use std::{sync::mpsc, time::Duration};

const MAX_UNITS: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // The shared code names all three.
pub enum Mode {
    Off,
    Button,
    Auto,
}
pub struct ClipboardText {
    pub text: String,
    pub truncated: bool,
}
pub fn mode() -> Mode {
    Mode::Button
}

/// The program that copied it hands it over itself, and may hang; control must not wait for that.
pub fn read_text() -> Option<ClipboardText> {
    let (done, answer) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = done.send(
            arboard::Clipboard::new()
                .and_then(|mut clipboard| clipboard.get_text())
                .ok(),
        );
    });
    answer
        .recv_timeout(Duration::from_millis(400))
        .ok()
        .flatten()
        .map(cut)
}

fn cut(text: String) -> ClipboardText {
    let mut units = 0;
    let end = text
        .char_indices()
        .find(|(_, character)| {
            units += character.len_utf16();
            units > MAX_UNITS
        })
        .map(|(at, _)| at);
    ClipboardText {
        truncated: end.is_some(),
        text: end.map_or(text.clone(), |end| text[..end].into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_between_characters() {
        let short = cut("grüße 😀".into());
        assert_eq!((short.text.as_str(), short.truncated), ("grüße 😀", false));
        let long = cut("😀".repeat(MAX_UNITS));
        assert!(long.truncated);
        assert_eq!(long.text.encode_utf16().count(), MAX_UNITS);
    }
}
