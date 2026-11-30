//! ADR 0069 stage 4a: the frames between the privileged desktop worker and the unprivileged network broker. Nothing
//! uses it yet; it exists so the boundary can be reviewed and tested on its own before the broker is built.
//!
//! Frame: `kind` (1 byte) · `length` (4 bytes, little endian) · `payload`. Each kind belongs to one direction and has
//! its own size limit; a frame of the wrong direction, an unknown kind, an oversized length or a frame out of order is
//! an error, and the caller ends the connection (fail closed). Lengths are checked before any payload is buffered.
use serde::{Deserialize, Serialize};

/// Which side is reading: the worker reads what the broker sends, and the other way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToBroker,
    ToWorker,
}

/// The data-channel lanes one connection carries (input, then the feature lanes); more are refused.
pub const MAX_LANES: u8 = 8;
/// A data-channel message is at most 4096 bytes on the wire to the viewer (ADR 0068); feature lanes carry file chunks.
const MAX_LANE_MESSAGE: usize = 64 * 1024;
/// One encoded frame: a 4K keyframe at the highest bitrate stays well under this.
const MAX_VIDEO: usize = 4 * 1024 * 1024;
const MAX_START: usize = 4096;
const MAX_STATS: usize = 1024;

/// The connection the broker is to open, signed for this lease by the worker (the broker never holds the key).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Start {
    pub lease_id: String,
    pub instance_id: String,
    pub console_session_id: u32,
    /// Single-use, short-lived signaling proof (base64), opaque to the broker.
    pub proof: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    // Worker → broker.
    Start(Start),
    /// One encoded H.264 frame and how long it is shown (microseconds).
    Video {
        duration_us: u32,
        bytes: Vec<u8>,
    },
    /// A message for the viewer on a data-channel lane.
    Send {
        lane: u8,
        text: bool,
        bytes: Vec<u8>,
    },
    Stop,
    // Broker → worker.
    Connected,
    /// A message from the viewer on a data-channel lane.
    Received {
        lane: u8,
        text: bool,
        bytes: Vec<u8>,
    },
    /// Counts only (never addresses or contents), as JSON.
    Stats(Vec<u8>),
    Closed,
}

impl Frame {
    fn code(&self) -> u8 {
        match self {
            Self::Start(_) => 1,
            Self::Video { .. } => 2,
            Self::Send { .. } => 3,
            Self::Stop => 4,
            Self::Connected => 16,
            Self::Received { .. } => 17,
            Self::Stats(_) => 18,
            Self::Closed => 19,
        }
    }
    /// The direction a kind travels in, and the largest payload it may carry.
    fn rule(code: u8) -> Option<(Direction, usize)> {
        Some(match code {
            1 => (Direction::ToBroker, MAX_START),
            2 => (Direction::ToBroker, 4 + MAX_VIDEO),
            3 => (Direction::ToBroker, 2 + MAX_LANE_MESSAGE),
            4 => (Direction::ToBroker, 0),
            16 => (Direction::ToWorker, 0),
            17 => (Direction::ToWorker, 2 + MAX_LANE_MESSAGE),
            18 => (Direction::ToWorker, MAX_STATS),
            19 => (Direction::ToWorker, 0),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    UnknownKind,
    WrongDirection,
    TooLarge,
    Malformed,
    OutOfOrder,
}

/// One frame as bytes, checked the same way the far side will check it.
pub fn encode(frame: &Frame) -> Result<Vec<u8>, WireError> {
    let payload = match frame {
        Frame::Start(start) => serde_json::to_vec(start).map_err(|_| WireError::Malformed)?,
        Frame::Video { duration_us, bytes } => {
            let mut payload = duration_us.to_le_bytes().to_vec();
            payload.extend_from_slice(bytes);
            payload
        }
        Frame::Send { lane, text, bytes } | Frame::Received { lane, text, bytes } => {
            if *lane >= MAX_LANES {
                return Err(WireError::Malformed);
            }
            let mut payload = vec![*lane, u8::from(*text)];
            payload.extend_from_slice(bytes);
            payload
        }
        Frame::Stats(bytes) => bytes.clone(),
        Frame::Stop | Frame::Connected | Frame::Closed => Vec::new(),
    };
    let code = frame.code();
    let (_, limit) = Frame::rule(code).ok_or(WireError::UnknownKind)?;
    if payload.len() > limit {
        return Err(WireError::TooLarge);
    }
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(code);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

fn parse(code: u8, payload: Vec<u8>) -> Result<Frame, WireError> {
    let lane = |payload: &[u8]| -> Result<(u8, bool, Vec<u8>), WireError> {
        match payload {
            [lane, text @ (0 | 1), rest @ ..] if *lane < MAX_LANES => {
                Ok((*lane, *text == 1, rest.to_vec()))
            }
            _ => Err(WireError::Malformed),
        }
    };
    Ok(match code {
        1 => {
            let start: Start =
                serde_json::from_slice(&payload).map_err(|_| WireError::Malformed)?;
            if start.lease_id.is_empty()
                || start.instance_id.is_empty()
                || start.proof.is_empty()
                || !(1..=0xffff_fffe).contains(&start.console_session_id)
            {
                return Err(WireError::Malformed);
            }
            Frame::Start(start)
        }
        2 => {
            let (head, bytes) = payload.split_at_checked(4).ok_or(WireError::Malformed)?;
            if bytes.is_empty() {
                return Err(WireError::Malformed);
            }
            Frame::Video {
                duration_us: u32::from_le_bytes(head.try_into().map_err(|_| WireError::Malformed)?),
                bytes: bytes.to_vec(),
            }
        }
        3 => {
            let (lane, text, bytes) = lane(&payload)?;
            Frame::Send { lane, text, bytes }
        }
        4 => Frame::Stop,
        16 => Frame::Connected,
        17 => {
            let (lane, text, bytes) = lane(&payload)?;
            Frame::Received { lane, text, bytes }
        }
        18 => Frame::Stats(payload),
        19 => Frame::Closed,
        _ => return Err(WireError::UnknownKind),
    })
}

/// Reads frames for one side from bytes as they arrive, enforcing direction, sizes and order. After any error it
/// returns that error for good: the connection is over.
pub struct Decoder {
    reading: Direction,
    buffer: Vec<u8>,
    started: bool,
    finished: bool,
    failed: Option<WireError>,
}

impl Decoder {
    pub fn new(reading: Direction) -> Self {
        Self {
            reading,
            buffer: Vec::new(),
            started: false,
            finished: false,
            failed: None,
        }
    }

    /// Adds bytes read from the pipe.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.failed.is_none() {
            self.buffer.extend_from_slice(bytes);
        }
    }

    /// The next whole frame, None while more bytes are needed.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, WireError> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let result = self.take();
        if let Err(error) = &result {
            self.failed = Some(error.clone());
            self.buffer.clear();
        }
        result
    }

    fn take(&mut self) -> Result<Option<Frame>, WireError> {
        let Some(&code) = self.buffer.first() else {
            return Ok(None);
        };
        let (direction, limit) = Frame::rule(code).ok_or(WireError::UnknownKind)?;
        if direction != self.reading {
            return Err(WireError::WrongDirection);
        }
        if self.buffer.len() < 5 {
            return Ok(None);
        }
        let length = u32::from_le_bytes([
            self.buffer[1],
            self.buffer[2],
            self.buffer[3],
            self.buffer[4],
        ]) as usize;
        // Checked before waiting for (or keeping) the payload: a huge length is refused, never buffered.
        if length > limit {
            return Err(WireError::TooLarge);
        }
        if self.buffer.len() < 5 + length {
            return Ok(None);
        }
        let payload = self.buffer[5..5 + length].to_vec();
        self.buffer.drain(..5 + length);
        let frame = parse(code, payload)?;
        // Order: the broker hears Start once, first; nothing follows Stop or Closed.
        if self.finished {
            return Err(WireError::OutOfOrder);
        }
        match (&frame, self.reading) {
            (Frame::Start(_), _) if self.started => return Err(WireError::OutOfOrder),
            (Frame::Start(_), _) => self.started = true,
            (_, Direction::ToBroker) if !self.started => return Err(WireError::OutOfOrder),
            _ => {}
        }
        if matches!(frame, Frame::Stop | Frame::Closed) {
            self.finished = true;
        }
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Frame {
        Frame::Start(Start {
            lease_id: "lease".into(),
            instance_id: "instance".into(),
            console_session_id: 2,
            proof: "cHJvb2Y=".into(),
        })
    }

    fn read(direction: Direction, frames: &[Frame]) -> Result<Vec<Frame>, WireError> {
        let mut decoder = Decoder::new(direction);
        let mut out = Vec::new();
        for frame in frames {
            // Byte by byte: a frame split anywhere still arrives whole.
            for byte in encode(frame)? {
                decoder.push(&[byte]);
                if let Some(frame) = decoder.next_frame()? {
                    out.push(frame);
                }
            }
        }
        Ok(out)
    }

    #[test]
    fn frames_arrive_whole_in_order_however_the_pipe_splits_them() {
        let to_broker = [
            start(),
            Frame::Video {
                duration_us: 16_666,
                bytes: vec![0, 0, 0, 1, 0x65],
            },
            Frame::Send {
                lane: 0,
                text: true,
                bytes: b"{\"type\":\"display\"}".to_vec(),
            },
            Frame::Stop,
        ];
        assert_eq!(read(Direction::ToBroker, &to_broker).unwrap(), to_broker);
        let to_worker = [
            Frame::Connected,
            Frame::Received {
                lane: 3,
                text: false,
                bytes: vec![1, 2, 3],
            },
            Frame::Stats(b"{\"frames\":3}".to_vec()),
            Frame::Closed,
        ];
        assert_eq!(read(Direction::ToWorker, &to_worker).unwrap(), to_worker);
    }

    #[test]
    fn the_broker_cannot_send_what_only_the_worker_may_say() {
        // A broker forging Start, video or a Stop toward the worker is refused, as is the reverse.
        assert_eq!(
            read(Direction::ToWorker, &[start()]),
            Err(WireError::WrongDirection)
        );
        assert_eq!(
            read(
                Direction::ToBroker,
                &[
                    start(),
                    Frame::Received {
                        lane: 0,
                        text: true,
                        bytes: vec![]
                    }
                ]
            ),
            Err(WireError::WrongDirection)
        );
    }

    #[test]
    fn unknown_oversized_and_malformed_frames_end_the_connection_for_good() {
        let mut decoder = Decoder::new(Direction::ToWorker);
        decoder.push(&[99, 0, 0, 0, 0]);
        assert_eq!(decoder.next_frame(), Err(WireError::UnknownKind));
        // Once failed, always failed, whatever follows.
        decoder.push(&encode(&Frame::Connected).unwrap());
        assert_eq!(decoder.next_frame(), Err(WireError::UnknownKind));

        // A huge length is refused from the header alone, before any payload is kept.
        let mut decoder = Decoder::new(Direction::ToWorker);
        decoder.push(&[17, 0xff, 0xff, 0xff, 0x7f]);
        assert_eq!(decoder.next_frame(), Err(WireError::TooLarge));

        // A control frame with a payload, a lane out of range, a bad text flag, an empty video frame.
        let bad = |code: u8, payload: &[u8], direction| {
            let mut decoder = Decoder::new(direction);
            if direction == Direction::ToBroker && code != 1 {
                decoder.push(&encode(&start()).unwrap());
                decoder.next_frame().unwrap();
            }
            let mut bytes = vec![code];
            bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            bytes.extend_from_slice(payload);
            decoder.push(&bytes);
            decoder.next_frame()
        };
        assert_eq!(bad(16, &[1], Direction::ToWorker), Err(WireError::TooLarge));
        assert_eq!(
            bad(17, &[MAX_LANES, 1], Direction::ToWorker),
            Err(WireError::Malformed)
        );
        assert_eq!(
            bad(17, &[0, 2], Direction::ToWorker),
            Err(WireError::Malformed)
        );
        assert_eq!(
            bad(2, &[0, 0, 0, 0], Direction::ToBroker),
            Err(WireError::Malformed)
        );
        assert_eq!(
            bad(1, b"{\"leaseId\":\"x\"}", Direction::ToBroker),
            Err(WireError::Malformed)
        );
        assert_eq!(
            bad(
                1,
                b"{\"leaseId\":\"l\",\"instanceId\":\"i\",\"consoleSessionId\":0,\"proof\":\"p\"}",
                Direction::ToBroker
            ),
            Err(WireError::Malformed)
        );
        // Encoding refuses what decoding would.
        assert_eq!(
            encode(&Frame::Send {
                lane: MAX_LANES,
                text: true,
                bytes: vec![]
            }),
            Err(WireError::Malformed)
        );
        assert_eq!(
            encode(&Frame::Received {
                lane: 0,
                text: true,
                bytes: vec![0; MAX_LANE_MESSAGE + 1]
            }),
            Err(WireError::TooLarge)
        );
    }

    #[test]
    fn start_comes_once_and_first_and_nothing_follows_the_end() {
        let video = Frame::Video {
            duration_us: 1,
            bytes: vec![1],
        };
        assert_eq!(
            read(Direction::ToBroker, std::slice::from_ref(&video)),
            Err(WireError::OutOfOrder)
        );
        assert_eq!(
            read(Direction::ToBroker, &[start(), start()]),
            Err(WireError::OutOfOrder)
        );
        assert_eq!(
            read(Direction::ToBroker, &[start(), Frame::Stop, video]),
            Err(WireError::OutOfOrder)
        );
        assert_eq!(
            read(Direction::ToWorker, &[Frame::Closed, Frame::Connected]),
            Err(WireError::OutOfOrder)
        );
    }
}
