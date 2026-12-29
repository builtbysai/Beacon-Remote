//! ADR 0069 stage 4a: the frames between the privileged desktop worker (`broker_link.rs`) and the unprivileged network
//! broker (`broker.rs`).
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

/// The data-channel lanes one connection carries: input (0), the five feature lanes, then sound, the viewer's folder
/// and its camera, and copies of small frames (`signin_relay::lane_channel` names them); more are refused.
pub const MAX_LANES: u8 = 12;
/// A data-channel message is at most Chrome's own limit, as on the connection itself (each lane checks its own size).
pub const MAX_LANE_MESSAGE: usize = 256 * 1024;
/// Bytes one lane may have on their way in one direction before its sender waits for `Sent` or `Taken`. A lane that is
/// not being read therefore holds up only itself, never the video or the input, and neither side can be made to buffer
/// more than this.
pub const LANE_WINDOW: usize = 1024 * 1024;
/// Encoded frames on their way to the network before the next one waits (the worker then skips captures).
pub const VIDEO_WINDOW: usize = 2;
/// One encoded frame: a 4K keyframe at the highest bitrate stays well under this.
const MAX_VIDEO: usize = 4 * 1024 * 1024;
const MAX_START: usize = 4096;
const MAX_STATS: usize = 1024;
/// A permission step or answer (JSON), as on the relay's control lane.
const MAX_PERMISSION: usize = 4096;

/// The connection the broker is to open, signed for this lease by the worker (the broker never holds the key).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Start {
    pub lease_id: String,
    pub instance_id: String,
    pub console_session_id: u32,
    /// The server this computer is paired with.
    pub server: String,
    /// The worker's public key for this lease, which the server repeats to the viewer.
    pub worker_public_key: String,
    /// Single-use, short-lived signaling proof (the request's `Authorization` value), opaque to the broker.
    pub proof: String,
    /// This computer takes connections from its own network only (ADR 0109).
    pub home_only: bool,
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
    /// Open a lane's data channel (the broker knows each lane's name; the input lane opens with the connection).
    OpenLane(u8),
    CloseLane(u8),
    /// The worker is done with this many bytes the viewer sent on a lane.
    Taken {
        lane: u8,
        bytes: u32,
    },
    /// The owner's permission options or decision, for the viewer's signaling.
    Answer(Vec<u8>),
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
    Opened(u8),
    /// Said exactly once for every lane that was opened, whoever closed it.
    LaneClosed(u8),
    /// This many bytes of a lane are on their way to the viewer.
    Sent {
        lane: u8,
        bytes: u32,
    },
    /// One encoded frame has been handed to the network.
    VideoSent,
    /// The viewer lost a keyframe and asks for a new one.
    Keyframe,
    /// A permission step from the server, for the owner's feature relay (the worker checks it again).
    Permission(Vec<u8>),
    Closed,
}

impl Frame {
    fn code(&self) -> u8 {
        match self {
            Self::Start(_) => 1,
            Self::Video { .. } => 2,
            Self::Send { .. } => 3,
            Self::Stop => 4,
            Self::OpenLane(_) => 5,
            Self::CloseLane(_) => 6,
            Self::Taken { .. } => 7,
            Self::Answer(_) => 8,
            Self::Connected => 16,
            Self::Received { .. } => 17,
            Self::Stats(_) => 18,
            Self::Closed => 19,
            Self::Opened(_) => 20,
            Self::LaneClosed(_) => 21,
            Self::Sent { .. } => 22,
            Self::VideoSent => 23,
            Self::Keyframe => 24,
            Self::Permission(_) => 25,
        }
    }
    /// The direction a kind travels in, and the largest payload it may carry.
    fn rule(code: u8) -> Option<(Direction, usize)> {
        Some(match code {
            1 => (Direction::ToBroker, MAX_START),
            2 => (Direction::ToBroker, 4 + MAX_VIDEO),
            3 => (Direction::ToBroker, 2 + MAX_LANE_MESSAGE),
            4 => (Direction::ToBroker, 0),
            5 | 6 => (Direction::ToBroker, 1),
            7 => (Direction::ToBroker, 5),
            8 => (Direction::ToBroker, MAX_PERMISSION),
            16 => (Direction::ToWorker, 0),
            17 => (Direction::ToWorker, 2 + MAX_LANE_MESSAGE),
            18 => (Direction::ToWorker, MAX_STATS),
            19 => (Direction::ToWorker, 0),
            20 | 21 => (Direction::ToWorker, 1),
            22 => (Direction::ToWorker, 5),
            23 | 24 => (Direction::ToWorker, 0),
            25 => (Direction::ToWorker, MAX_PERMISSION),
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
        Frame::OpenLane(lane)
        | Frame::CloseLane(lane)
        | Frame::Opened(lane)
        | Frame::LaneClosed(lane) => {
            if *lane >= MAX_LANES {
                return Err(WireError::Malformed);
            }
            vec![*lane]
        }
        Frame::Taken { lane, bytes } | Frame::Sent { lane, bytes } => {
            if *lane >= MAX_LANES {
                return Err(WireError::Malformed);
            }
            let mut payload = vec![*lane];
            payload.extend_from_slice(&bytes.to_le_bytes());
            payload
        }
        Frame::Stats(bytes) | Frame::Answer(bytes) | Frame::Permission(bytes) => bytes.clone(),
        Frame::Stop | Frame::Connected | Frame::Closed | Frame::VideoSent | Frame::Keyframe => {
            Vec::new()
        }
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

/// A video frame, copied once into memory that is cleared after it is written.
pub fn encode_video(
    duration_us: u32,
    bytes: &[u8],
) -> Result<zeroize::Zeroizing<Vec<u8>>, WireError> {
    if bytes.is_empty() || bytes.len() > MAX_VIDEO {
        return Err(WireError::TooLarge);
    }
    let mut out = zeroize::Zeroizing::new(Vec::with_capacity(9 + bytes.len()));
    out.push(2);
    out.extend_from_slice(&(4 + bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&duration_us.to_le_bytes());
    out.extend_from_slice(bytes);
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
    let only_lane = |payload: &[u8]| match payload {
        [lane] if *lane < MAX_LANES => Ok(*lane),
        _ => Err(WireError::Malformed),
    };
    let count = |payload: &[u8]| match payload {
        [lane, a, b, c, d] if *lane < MAX_LANES => {
            Ok((*lane, u32::from_le_bytes([*a, *b, *c, *d])))
        }
        _ => Err(WireError::Malformed),
    };
    Ok(match code {
        1 => {
            let start: Start =
                serde_json::from_slice(&payload).map_err(|_| WireError::Malformed)?;
            if start.lease_id.is_empty()
                || start.instance_id.is_empty()
                || start.proof.is_empty()
                || start.server.is_empty()
                || start.worker_public_key.is_empty()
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
        5 => Frame::OpenLane(only_lane(&payload)?),
        6 => Frame::CloseLane(only_lane(&payload)?),
        7 => {
            let (lane, bytes) = count(&payload)?;
            Frame::Taken { lane, bytes }
        }
        8 => Frame::Answer(payload),
        16 => Frame::Connected,
        17 => {
            let (lane, text, bytes) = lane(&payload)?;
            Frame::Received { lane, text, bytes }
        }
        18 => Frame::Stats(payload),
        19 => Frame::Closed,
        20 => Frame::Opened(only_lane(&payload)?),
        21 => Frame::LaneClosed(only_lane(&payload)?),
        22 => {
            let (lane, bytes) = count(&payload)?;
            Frame::Sent { lane, bytes }
        }
        23 => Frame::VideoSent,
        24 => Frame::Keyframe,
        25 => Frame::Permission(payload),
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
            server: "https://example.test/".into(),
            worker_public_key: "a2V5".into(),
            proof: "Beacon-SignIn cHJvb2Y".into(),
            home_only: true,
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
            Frame::OpenLane(6),
            Frame::Taken {
                lane: 6,
                bytes: 70_000,
            },
            Frame::CloseLane(6),
            Frame::Answer(b"{}".to_vec()),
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
            Frame::Opened(8),
            Frame::Sent { lane: 8, bytes: 1 },
            Frame::LaneClosed(8),
            Frame::VideoSent,
            Frame::Keyframe,
            Frame::Permission(b"{}".to_vec()),
            Frame::Closed,
        ];
        assert_eq!(read(Direction::ToWorker, &to_worker).unwrap(), to_worker);
    }

    #[test]
    fn a_video_frame_is_the_same_however_it_was_encoded() {
        let frame = Frame::Video {
            duration_us: 7,
            bytes: vec![1, 2, 3],
        };
        assert_eq!(
            *encode_video(7, &[1, 2, 3]).unwrap(),
            encode(&frame).unwrap()
        );
        assert!(encode_video(7, &[]).is_err());
        assert!(encode_video(7, &vec![0; MAX_VIDEO + 1]).is_err());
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
        for (code, payload, direction) in [
            (5, &[MAX_LANES][..], Direction::ToBroker),
            (6, &[], Direction::ToBroker),
            (7, &[0, 1, 0], Direction::ToBroker),
            (20, &[MAX_LANES], Direction::ToWorker),
            (22, &[MAX_LANES, 1, 0, 0, 0], Direction::ToWorker),
        ] {
            assert_eq!(
                bad(code, payload, direction),
                Err(WireError::Malformed),
                "{code}"
            );
        }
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
                b"{\"leaseId\":\"l\",\"instanceId\":\"i\",\"consoleSessionId\":0,\"server\":\"s\",\"workerPublicKey\":\"k\",\"proof\":\"p\"}",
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
