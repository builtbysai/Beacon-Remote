//! The viewer's camera on the wire (roadmap M6, ADR 0073): H.264 frames from the browser, each split into parts on a
//! lane that neither orders nor resends. This puts frames back together, checks every size before anything is
//! decoded, and says when only a new keyframe can repair the picture. It touches no device and decodes nothing.
//!
//! Part: version (1) · flags (1, bit 0 = keyframe) · part (1) · parts (1) · frame number (4, little endian)
//! · width (2) · height (2) · capture time in milliseconds (4) · encoded bytes.
use std::collections::BTreeMap;

pub const VERSION: u8 = 1;
pub const HEADER: usize = 16;
/// Encoded bytes in one part at most, and parts in one frame at most.
pub const MAX_PART: usize = 60 * 1024;
pub const MAX_PARTS: u8 = 8;
pub const MAX_WIDTH: u16 = 1280;
pub const MAX_HEIGHT: u16 = 720;
/// Frames being put together at once: enough for parts that overtake each other, never a growing queue.
const PENDING: usize = 3;
/// A frame number this far from the last one is not a later frame of the same camera.
const MAX_AHEAD: u32 = 300;

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub number: u32,
    pub key: bool,
    pub width: u16,
    pub height: u16,
    pub time_ms: u32,
    pub bytes: Vec<u8>,
}

struct Partial {
    key: bool,
    width: u16,
    height: u16,
    time_ms: u32,
    parts: Vec<Option<Vec<u8>>>,
}

impl Partial {
    fn complete(&self) -> bool {
        self.parts.iter().all(Option::is_some)
    }
}

/// Puts one camera's frames back together. Frames come out in order; after a gap nothing comes out until a keyframe.
#[derive(Default)]
pub struct Assembler {
    pending: BTreeMap<u32, Partial>,
    last: Option<u32>,
    synced: bool,
}

impl Assembler {
    /// The picture cannot continue without a keyframe: ask the viewer for one.
    pub fn needs_key(&self) -> bool {
        !self.synced
    }

    /// The decoder refused a frame, so what follows builds on a picture it does not have.
    pub fn lost(&mut self) {
        self.synced = false;
    }

    /// Takes one message from the lane. An invalid one is an error and changes nothing.
    pub fn push(&mut self, message: &[u8]) -> Result<Vec<Frame>, &'static str> {
        if message.len() <= HEADER || message.len() > HEADER + MAX_PART {
            return Err("Camera part has an invalid size");
        }
        let word = |at: usize| u16::from_le_bytes([message[at], message[at + 1]]);
        let long = |at: usize| u32::from_le_bytes(message[at..at + 4].try_into().unwrap());
        let (flags, part, parts, number) = (message[1], message[2], message[3], long(4));
        let (width, height, time_ms) = (word(8), word(10), long(12));
        if message[0] != VERSION || flags > 1 {
            return Err("Unknown camera part");
        }
        if parts == 0 || parts > MAX_PARTS || part >= parts {
            return Err("Camera part out of range");
        }
        if !(16..=MAX_WIDTH).contains(&width)
            || !(16..=MAX_HEIGHT).contains(&height)
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
        {
            return Err("Camera size out of range");
        }
        let key = flags == 1;
        if let Some(last) = self.last {
            if number <= last {
                return Ok(Vec::new()); // Late, or shown already.
            }
            if number - last > MAX_AHEAD && !key {
                return Err("Camera frame number out of range");
            }
        }
        let partial = self.pending.entry(number).or_insert_with(|| Partial {
            key,
            width,
            height,
            time_ms,
            parts: vec![None; usize::from(parts)],
        });
        if (partial.key, partial.width, partial.height, partial.time_ms)
            != (key, width, height, time_ms)
            || partial.parts.len() != usize::from(parts)
        {
            return Err("Camera parts of one frame disagree");
        }
        partial.parts[usize::from(part)] = Some(message[HEADER..].to_vec());
        while self.pending.len() > PENDING {
            self.pending.pop_first();
        }
        Ok(self.ready())
    }

    fn ready(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        loop {
            // A whole keyframe starts the picture again whatever was lost before it.
            let key = (!self.synced)
                .then(|| {
                    self.pending
                        .iter()
                        .find(|(_, partial)| partial.key && partial.complete())
                        .map(|(number, _)| *number)
                })
                .flatten();
            let next = key.or_else(|| {
                let next = self.last?.checked_add(1)?;
                (self.synced && self.pending.get(&next).is_some_and(Partial::complete))
                    .then_some(next)
            });
            let Some(number) = next else { break };
            let partial = self.pending.remove(&number).expect("just found");
            self.pending = self.pending.split_off(&number);
            self.last = Some(number);
            self.synced = true;
            frames.push(Frame {
                number,
                key: partial.key,
                width: partial.width,
                height: partial.height,
                time_ms: partial.time_ms,
                bytes: partial.parts.into_iter().flatten().flatten().collect(),
            });
        }
        // Two later frames have arrived whole and the next one has not: it is lost, not late.
        if self.synced && self.pending.values().filter(|p| p.complete()).count() >= 2 {
            self.synced = false;
            frames.extend(self.ready());
        }
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(number: u32, key: bool, part: u8, parts: u8, bytes: &[u8]) -> Vec<u8> {
        let mut message = vec![VERSION, u8::from(key), part, parts];
        message.extend(number.to_le_bytes());
        message.extend(640u16.to_le_bytes());
        message.extend(480u16.to_le_bytes());
        message.extend((number * 33).to_le_bytes());
        message.extend(bytes);
        message
    }
    fn numbers(frames: Vec<Frame>) -> Vec<u32> {
        frames.into_iter().map(|frame| frame.number).collect()
    }

    #[test]
    fn the_browser_and_this_side_agree_on_the_header() {
        // The same bytes are checked in apps/web/test/camera-sender.test.ts.
        let message = [1, 1, 0, 1, 7, 0, 0, 0, 0, 5, 208, 2, 232, 3, 0, 0, 170, 187];
        let frames = Assembler::default().push(&message).unwrap();
        assert_eq!(
            frames,
            [Frame {
                number: 7,
                key: true,
                width: 1280,
                height: 720,
                time_ms: 1000,
                bytes: vec![170, 187],
            }]
        );
    }

    #[test]
    fn parts_that_overtake_each_other_still_make_whole_frames_in_order() {
        let mut camera = Assembler::default();
        assert!(camera.needs_key());
        assert!(camera.push(&part(1, true, 1, 2, b"b")).unwrap().is_empty());
        assert!(camera.push(&part(2, false, 0, 1, b"c")).unwrap().is_empty());
        let frames = camera.push(&part(1, true, 0, 2, b"a")).unwrap();
        assert_eq!(frames[0].bytes, b"ab");
        assert_eq!(numbers(frames), [1, 2]);
        assert!(!camera.needs_key());
        // A repeat or a late part shows nothing twice.
        assert!(camera.push(&part(2, false, 0, 1, b"c")).unwrap().is_empty());
    }

    #[test]
    fn after_a_lost_frame_nothing_shows_until_a_keyframe() {
        let mut camera = Assembler::default();
        assert_eq!(
            numbers(camera.push(&part(1, true, 0, 1, b"k")).unwrap()),
            [1]
        );
        assert!(camera.push(&part(3, false, 0, 1, b"x")).unwrap().is_empty());
        assert!(!camera.needs_key(), "one later frame may only be early");
        assert!(camera.push(&part(4, false, 0, 1, b"x")).unwrap().is_empty());
        assert!(camera.needs_key());
        assert!(camera.push(&part(5, false, 0, 1, b"x")).unwrap().is_empty());
        assert_eq!(
            numbers(camera.push(&part(6, true, 0, 1, b"k")).unwrap()),
            [6]
        );
        assert_eq!(
            numbers(camera.push(&part(7, false, 0, 1, b"x")).unwrap()),
            [7]
        );
        camera.lost();
        assert!(camera.push(&part(8, false, 0, 1, b"x")).unwrap().is_empty());
        assert!(camera.needs_key());
    }

    #[test]
    fn invalid_parts_are_refused_and_never_pile_up() {
        let mut camera = Assembler::default();
        let good = part(1, true, 0, 1, b"k");
        for (at, value) in [
            (0, 2),
            (1, 2),
            (2, 1),
            (3, 0),
            (3, 9),
            (8, 129),
            (9, 255),
            (11, 255),
        ] {
            let mut bad = good.clone();
            bad[at] = value;
            assert!(camera.push(&bad).is_err(), "byte {at} = {value}");
        }
        assert!(camera.push(&good[..HEADER]).is_err());
        assert!(camera
            .push(&part(1, true, 0, 1, &vec![0; MAX_PART + 1]))
            .is_err());
        assert!(camera.push(&part(1, true, 0, 2, b"a")).unwrap().is_empty());
        assert!(camera.push(&part(1, false, 1, 2, b"b")).is_err());
        for number in 2..50 {
            let _ = camera.push(&part(number, false, 0, 2, b"a"));
            assert!(camera.pending.len() <= PENDING);
        }
    }
}
