//! ADR 0068 stage 2: the frames that carry feature channels (files, clipboard, drive, print, UI tree) between the
//! sign-in worker, which owns the one console connection, and the signed-in user's own session process, which runs
//! the features with the user's rights. One local pipe carries several channels; each frame says which channel, what
//! kind of message, and how long it is. The relay copies messages; it never interprets their contents.
//!
//! Frame: `channel` (1 byte) · `kind` (1 byte) · `length` (4 bytes, little endian) · `payload`.
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest payload one frame may carry. File chunks are far smaller; anything larger is refused, never buffered.
pub const MAX_PAYLOAD: usize = 4 * 1024 * 1024;
/// Channels one relay may carry.
pub const MAX_CHANNELS: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The channel is open at the far end.
    Open,
    Text,
    Binary,
    /// The channel closed at the far end; no more frames for it.
    Close,
}

impl Kind {
    fn code(self) -> u8 {
        match self {
            Self::Open => 1,
            Self::Text => 2,
            Self::Binary => 3,
            Self::Close => 4,
        }
    }
    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => Self::Open,
            2 => Self::Text,
            3 => Self::Binary,
            4 => Self::Close,
            _ => return None,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub channel: u8,
    pub kind: Kind,
    pub payload: Vec<u8>,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn check(channel: u8, kind: Kind, length: usize) -> io::Result<()> {
    if channel >= MAX_CHANNELS {
        return Err(invalid("Relay channel out of range"));
    }
    if length > MAX_PAYLOAD {
        return Err(invalid("Relay frame too large"));
    }
    if matches!(kind, Kind::Open | Kind::Close) && length != 0 {
        return Err(invalid("Relay control frames carry no payload"));
    }
    Ok(())
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    out: &mut W,
    channel: u8,
    kind: Kind,
    payload: &[u8],
) -> io::Result<()> {
    check(channel, kind, payload.len())?;
    let mut header = [0u8; 6];
    header[0] = channel;
    header[1] = kind.code();
    header[2..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    out.write_all(&header).await?;
    out.write_all(payload).await?;
    out.flush().await
}

/// The next frame, or None at a clean end of the stream (between frames).
pub async fn read_frame<R: AsyncRead + Unpin>(input: &mut R) -> io::Result<Option<Frame>> {
    let mut header = [0u8; 6];
    match input.read_exact(&mut header).await {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let kind = Kind::from_code(header[1]).ok_or_else(|| invalid("Unknown relay frame kind"))?;
    let length = u32::from_le_bytes([header[2], header[3], header[4], header[5]]) as usize;
    check(header[0], kind, length)?;
    let mut payload = vec![0u8; length];
    input.read_exact(&mut payload).await?;
    Ok(Some(Frame {
        channel: header[0],
        kind,
        payload,
    }))
}

/// Whether a connecting process is the installed sign-in agent (under Program Files\Beacon Remote Sign-in).
pub fn is_signin_agent(image: &std::path::Path, program_files: &std::path::Path) -> bool {
    let root = program_files.join("Beacon Remote Sign-in");
    image.starts_with(&root)
        && image
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("beacon-remote-agent.exe"))
        && !image.components().any(|part| part.as_os_str() == "..")
}

/// What the relay knows of a client that connected to its pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// LocalSystem, and its program is the installed sign-in agent.
    Agent,
    /// LocalSystem, but its program could not be read, so it is not shown to be the sign-in agent.
    Unverified,
    /// Not LocalSystem, or another program.
    Refused,
}

/// Decides about a client of the relay pipe: `local_system` from its token, `image` its program when that could be read.
/// Only [`Admission::Agent`] is a client shown to be the sign-in agent.
pub fn admission(
    local_system: bool,
    image: Option<&std::path::Path>,
    program_files: &std::path::Path,
) -> Admission {
    match image {
        _ if !local_system => Admission::Refused,
        None => Admission::Unverified,
        Some(image) if is_signin_agent(image, program_files) => Admission::Agent,
        Some(_) => Admission::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// Program Files and the installed sign-in agent in it, spelt the way this platform spells paths.
    fn installed() -> (PathBuf, PathBuf) {
        let files = Path::new(if cfg!(windows) { r"C:\" } else { "/" }).join("Program Files");
        let agent = files
            .join("Beacon Remote Sign-in")
            .join("76d6")
            .join("abc")
            .join("beacon-remote-agent.exe");
        (files, agent)
    }

    #[test]
    fn a_relay_client_counts_as_the_signin_agent_only_when_its_program_was_read() {
        let (files, agent) = installed();
        assert_eq!(admission(true, Some(&agent), &files), Admission::Agent);
        assert_eq!(admission(true, None, &files), Admission::Unverified);
        assert_eq!(admission(false, Some(&agent), &files), Admission::Refused);
        assert_eq!(admission(false, None, &files), Admission::Refused);
        let other = files.join("Other").join("cmd.exe");
        assert_eq!(admission(true, Some(&other), &files), Admission::Refused);
    }

    #[test]
    fn only_the_installed_signin_agent_may_connect() {
        let (files, agent) = installed();
        assert!(is_signin_agent(&agent, &files));
        let signin = files.join("Beacon Remote Sign-in");
        for refused in [
            files
                .join("Users")
                .join("Ann")
                .join("beacon-remote-agent.exe"),
            signin.join("x").join("other.exe"),
            signin
                .join("..")
                .join("Evil")
                .join("beacon-remote-agent.exe"),
            files.join("Beacon Remote").join("beacon-remote-agent.exe"),
        ] {
            assert!(!is_signin_agent(&refused, &files), "{}", refused.display());
        }
    }

    #[tokio::test]
    async fn frames_round_trip_and_end_cleanly() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        write_frame(&mut a, 0, Kind::Open, &[]).await.unwrap();
        write_frame(&mut a, 3, Kind::Text, b"{\"type\":\"hello\"}")
            .await
            .unwrap();
        write_frame(&mut a, 3, Kind::Binary, &[0, 1, 2, 255])
            .await
            .unwrap();
        write_frame(&mut a, 3, Kind::Close, &[]).await.unwrap();
        drop(a);
        let mut seen = Vec::new();
        while let Some(frame) = read_frame(&mut b).await.unwrap() {
            seen.push(frame);
        }
        assert_eq!(seen.len(), 4);
        assert_eq!(seen[1].payload, b"{\"type\":\"hello\"}");
        assert_eq!(seen[2].kind, Kind::Binary);
        assert_eq!(seen[3].kind, Kind::Close);
    }

    #[tokio::test]
    async fn out_of_range_oversized_and_unknown_frames_are_refused() {
        let (mut a, _b) = tokio::io::duplex(1024);
        assert!(write_frame(&mut a, MAX_CHANNELS, Kind::Text, b"x")
            .await
            .is_err());
        assert!(write_frame(&mut a, 0, Kind::Open, b"x").await.is_err());
        for header in [
            [0u8, 9, 0, 0, 0, 0],
            [MAX_CHANNELS, 2, 0, 0, 0, 0],
            [0, 2, 0xff, 0xff, 0xff, 0x7f],
        ] {
            let (mut w, mut r) = tokio::io::duplex(1024);
            w.write_all(&header).await.unwrap();
            drop(w);
            assert!(read_frame(&mut r).await.is_err());
        }
    }
}
