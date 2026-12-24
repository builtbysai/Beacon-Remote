//! The `beacon-folder-v1` lane (ADR 0072, roadmap M4): the computer asks the viewer about the folder it shares, and
//! the viewer answers. Requests (text, computer to viewer): `{"op":"list","id","path"}` and
//! `{"op":"read","id","path","offset","length"}`. Answers (viewer to computer): a list as text
//! `{"id","entries":[{"name","dir","size","modified"}]}` or `{"id","error"}`, and a read as binary pieces: 4-byte id,
//! 8-byte offset (both big-endian), then the bytes.
//!
//! Read-write (only when the viewer announced `{"op":"share","write":true}` on opening): `{"op":"write","id","path","size"}`,
//! then the file as binary pieces from the computer in the same format, then `{"op":"commit","id"}`;
//! `{"op":"delete","id","path"}`, `{"op":"rename","id","path","to"}` (same folder) and `{"op":"mkdir","id","path"}`.
//! Each is answered `{"id","done":true}` or `{"id","error"}`. Every answer is untrusted: this module checks names, sizes and
//! ranges before anything reaches the file system.
use serde::Deserialize;

/// Folder levels at most.
pub const MAX_DEPTH: usize = 32;
/// Entries in one folder at most (more are not shown).
pub const MAX_ENTRIES: usize = 10_000;
/// Bytes asked for in one read at most.
pub const MAX_READ: u64 = 1024 * 1024;
/// Bytes in one read piece at most (a lane message).
pub const MAX_PIECE: usize = 64 * 1024;
/// Header of a read piece: id, offset.
pub const PIECE_HEADER: usize = 12;
/// A file's size at most (what Windows' placeholders and the viewer's API both handle).
pub const MAX_FILE: u64 = 1 << 40;

/// A name Windows allows for a file or folder, as one path segment: no separators or reserved characters, not `.` or
/// `..`, no trailing dot or space, not a reserved device name, at most 255 UTF-16 units.
pub fn valid_name(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = name.split('.').next().unwrap_or("");
    !name.is_empty()
        && name.encode_utf16().count() <= 255
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        && !RESERVED
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(stem))
}

/// A path inside the shared folder: every segment a valid name, at most `MAX_DEPTH` deep.
pub fn valid_path(path: &[String]) -> bool {
    path.len() <= MAX_DEPTH && path.iter().all(|segment| valid_name(segment))
}

/// A request to the viewer.
pub fn list_request(id: u32, path: &[String]) -> String {
    serde_json::json!({"op": "list", "id": id, "path": path}).to_string()
}
/// A write's pieces, its commit, and the other changes (read-write shares only).
pub fn write_request(id: u32, path: &[String], size: u64) -> String {
    serde_json::json!({"op": "write", "id": id, "path": path, "size": size}).to_string()
}
pub fn commit_request(id: u32) -> String {
    serde_json::json!({"op": "commit", "id": id}).to_string()
}
pub fn delete_request(id: u32, path: &[String]) -> String {
    serde_json::json!({"op": "delete", "id": id, "path": path}).to_string()
}
pub fn rename_request(id: u32, path: &[String], to: &str) -> String {
    serde_json::json!({"op": "rename", "id": id, "path": path, "to": to}).to_string()
}
pub fn mkdir_request(id: u32, path: &[String]) -> String {
    serde_json::json!({"op": "mkdir", "id": id, "path": path}).to_string()
}
/// One piece of a file being written: id, offset, bytes (at most `MAX_PIECE`).
pub fn piece(id: u32, offset: u64, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PIECE_HEADER + bytes.len());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(bytes);
    out
}

/// The viewer's first message on the lane: whether the computer may change files there.
pub fn parse_share(text: &str) -> Option<bool> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Share {
        op: String,
        write: bool,
    }
    let share: Share = serde_json::from_str(text).ok()?;
    (share.op == "share").then_some(share.write)
}

pub fn read_request(id: u32, path: &[String], offset: u64, length: u64) -> String {
    serde_json::json!({"op": "read", "id": id, "path": path, "offset": offset, "length": length.min(MAX_READ)})
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    List { id: u32, entries: Vec<Entry> },
    Done { id: u32 },
    Error { id: u32, error: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAnswer {
    id: u32,
    entries: Option<Vec<Entry>>,
    error: Option<String>,
    done: Option<bool>,
}

/// A text answer from the viewer, checked: a list keeps only valid names (folders with size 0, files within
/// `MAX_FILE`), no repeats, at most `MAX_ENTRIES`; an error is one of the known words.
pub fn parse_answer(text: &str) -> Option<Answer> {
    if text.len() > 4 * 1024 * 1024 {
        return None;
    }
    let raw: RawAnswer = serde_json::from_str(text).ok()?;
    match (raw.entries, raw.error, raw.done) {
        (None, None, Some(true)) => Some(Answer::Done { id: raw.id }),
        (Some(entries), None, None) => {
            let mut seen = std::collections::HashSet::new();
            let entries = entries
                .into_iter()
                .filter(|entry| {
                    valid_name(&entry.name)
                        && entry.size <= MAX_FILE
                        && (!entry.dir || entry.size == 0)
                        && seen.insert(entry.name.to_lowercase())
                })
                .take(MAX_ENTRIES)
                .collect();
            Some(Answer::List {
                id: raw.id,
                entries,
            })
        }
        (None, Some(error), None)
            if matches!(error.as_str(), "missing" | "denied" | "invalid" | "busy") =>
        {
            Some(Answer::Error { id: raw.id, error })
        }
        _ => None,
    }
}

/// A binary read piece: (id, offset, bytes), if well formed.
pub fn parse_piece(message: &[u8]) -> Option<(u32, u64, &[u8])> {
    if message.len() <= PIECE_HEADER || message.len() > PIECE_HEADER + MAX_PIECE {
        return None;
    }
    let id = u32::from_be_bytes(message[0..4].try_into().ok()?);
    let offset = u64::from_be_bytes(message[4..12].try_into().ok()?);
    Some((id, offset, &message[PIECE_HEADER..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_windows_rules() {
        for good in ["report.docx", "My Photos", "été", "a.b.c", "x"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in [
            "", ".", "..", "a/b", "a\\b", "c:", "x*", "q?", "trail.", "trail ", "CON", "con.txt",
            "LPT1", "nul", "tab\t",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert!(!valid_name(&"a".repeat(256)));
        assert!(valid_path(&["a".into(), "b".into()]));
        assert!(!valid_path(&["a".into(), "..".into()]));
        assert!(!valid_path(&vec!["a".to_string(); MAX_DEPTH + 1]));
    }

    #[test]
    fn a_list_answer_keeps_only_what_windows_can_show() {
        let text = r#"{"id":4,"entries":[
            {"name":"a.txt","dir":false,"size":12,"modified":1},
            {"name":"A.TXT","dir":false,"size":3,"modified":1},
            {"name":"sub","dir":true,"size":0,"modified":2},
            {"name":"odd","dir":true,"size":5,"modified":2},
            {"name":"../x","dir":false,"size":1,"modified":3}
        ]}"#;
        let Some(Answer::List { id, entries }) = parse_answer(text) else {
            panic!("a list")
        };
        assert_eq!(id, 4);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a.txt", "sub"]
        );
        assert_eq!(
            parse_answer(r#"{"id":1,"error":"denied"}"#),
            Some(Answer::Error {
                id: 1,
                error: "denied".into()
            })
        );
        assert_eq!(parse_answer(r#"{"id":1,"error":"anything"}"#), None);
        assert_eq!(
            parse_answer(r#"{"id":1,"entries":[],"error":"missing"}"#),
            None
        );
        assert_eq!(parse_answer(r#"{"id":1,"entries":[],"extra":1}"#), None);
    }

    #[test]
    fn changes_have_the_documented_shape() {
        assert_eq!(parse_share(r#"{"op":"share","write":true}"#), Some(true));
        assert_eq!(parse_share(r#"{"op":"share","write":false}"#), Some(false));
        assert_eq!(parse_share(r#"{"op":"share","write":1}"#), None);
        assert_eq!(parse_share(r#"{"op":"list","write":true}"#), None);
        assert_eq!(
            parse_answer(r#"{"id":3,"done":true}"#),
            Some(Answer::Done { id: 3 })
        );
        assert_eq!(parse_answer(r#"{"id":3,"done":false}"#), None);
        assert_eq!(parse_answer(r#"{"id":3,"done":true,"error":"busy"}"#), None);
        let path = vec!["a.txt".to_string()];
        let write: serde_json::Value = serde_json::from_str(&write_request(2, &path, 9)).unwrap();
        assert_eq!(
            (write["op"].as_str(), write["size"].as_u64()),
            (Some("write"), Some(9))
        );
        let rename: serde_json::Value =
            serde_json::from_str(&rename_request(2, &path, "b.txt")).unwrap();
        assert_eq!(rename["to"], "b.txt");
        assert_eq!(
            parse_piece(&piece(5, 64, b"xyz")),
            Some((5, 64, &b"xyz"[..]))
        );
    }

    #[test]
    fn requests_and_read_pieces_have_the_documented_shape() {
        let path = vec!["Docs".to_string(), "a.txt".to_string()];
        let read: serde_json::Value =
            serde_json::from_str(&read_request(7, &path, 10, 5 * MAX_READ)).unwrap();
        assert_eq!(
            read["length"], MAX_READ,
            "a read never asks for more than the limit"
        );
        assert_eq!(read["path"][1], "a.txt");
        let mut piece = 7u32.to_be_bytes().to_vec();
        piece.extend_from_slice(&10u64.to_be_bytes());
        piece.extend_from_slice(b"hello");
        assert_eq!(parse_piece(&piece), Some((7, 10, &b"hello"[..])));
        assert_eq!(parse_piece(&piece[..PIECE_HEADER]), None, "no bytes");
        assert_eq!(
            parse_piece(&vec![0; PIECE_HEADER + MAX_PIECE + 1]),
            None,
            "too large"
        );
    }
}
