//! ADR 0071, small frames twice: Chrome hands a page the video frames it received only on a 64 Hz clock, up to 16 ms
//! after they arrived, but a data-channel message at once. A viewer that asks gets a copy of each small frame (what a
//! key press or a click changes) on a channel of its own, beside the ordinary video, and shows whichever comes first.
//! The video stays complete without the copies: they are dropped, never waited for, whenever they cannot go at once.
use crate::{signin_lane::Lane, signin_scope::SignInScope};
use bytes::{Bytes, BytesMut};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use webrtc::data_channel::DataChannelEvent;
use zeroize::Zeroizing;

/// The largest frame copied: a key press that repaints much of a Full HD window is about 9 KB. A much bigger one takes
/// several round trips on a data channel, so the video wins anyway.
const MAX_COPY: usize = 16 * 1024;
/// Copies cost at most this much bandwidth on average, with a little in hand for a burst of typing.
const BYTES_PER_SECOND: f64 = 100_000.0;
const BURST: f64 = 32_000.0;
/// Names the frame counter among H.264 user data (an identifier of our own; decoders skip it). The viewer has the same.
const MARK: [u8; 16] = *b"beacon-frame-v1!";
/// The counter goes out seven bits a byte with the top bit set, so it can never look like a start code.
const COUNT_BYTES: usize = 5;

/// Where the first picture slice's start code begins, and whether it is a keyframe's.
fn first_slice(frame: &[u8]) -> Option<(usize, bool)> {
    let mut at = 0;
    while at + 3 < frame.len() {
        if frame[at] == 0 && frame[at + 1] == 0 && frame[at + 2] == 1 {
            let kind = frame[at + 3] & 0x1f;
            if kind == 1 || kind == 5 {
                // The four-byte form of the start code has one more zero in front.
                let start = at - usize::from(at > 0 && frame[at - 1] == 0);
                return Some((start, kind == 5));
            }
            at += 3;
        } else {
            at += 1;
        }
    }
    None
}
/// The frame with its counter in front of the picture, as an H.264 user-data unit, and whether it is a keyframe. None
/// for something that is not a frame.
fn marked(frame: &[u8], count: u64) -> Option<(Zeroizing<Vec<u8>>, bool)> {
    let (slice, key) = first_slice(frame)?;
    let mut unit = vec![0, 0, 0, 1, 6, 5, (MARK.len() + COUNT_BYTES) as u8];
    unit.extend_from_slice(&MARK);
    for index in (0..COUNT_BYTES).rev() {
        unit.push(0x80 | ((count >> (7 * index)) & 0x7f) as u8);
    }
    unit.push(0x80);
    // Its full size at once: growing it would leave a copy of the pixels behind.
    let mut out = Zeroizing::new(Vec::with_capacity(frame.len() + unit.len()));
    out.extend_from_slice(&frame[..slice]);
    out.extend_from_slice(&unit);
    out.extend_from_slice(&frame[slice..]);
    Some((out, key))
}

struct Budget {
    left: f64,
    at: Instant,
}
impl Budget {
    fn take(&mut self, now: Instant, bytes: usize) -> bool {
        let earned = now.saturating_duration_since(self.at).as_secs_f64() * BYTES_PER_SECOND;
        self.left = (self.left + earned).min(BURST);
        self.at = now;
        let enough = self.left >= bytes as f64;
        if enough {
            self.left -= bytes as f64;
        }
        enough
    }
}
/// One connection's copies, once the viewer asked and their channel was made.
pub(crate) struct FastFrames {
    copies: mpsc::Sender<Bytes>,
    count: u64,
    budget: Budget,
}
impl FastFrames {
    pub(crate) fn start(lane: Arc<dyn Lane>, scope: Arc<SignInScope>) -> Self {
        let (copies, waiting) = mpsc::channel(2);
        tokio::spawn(carry(lane, waiting, move || scope.authorize().is_ok()));
        Self {
            copies,
            count: 0,
            budget: Budget {
                left: BURST,
                at: Instant::now(),
            },
        }
    }
    /// Numbers a frame about to be sent as video. Returns the frame to send, and whether a copy may follow it.
    pub(crate) fn number(&mut self, frame: Zeroizing<Vec<u8>>) -> (Zeroizing<Vec<u8>>, bool) {
        match marked(&frame, self.count + 1) {
            Some((marked, key)) => {
                self.count += 1;
                let small = !key && marked.len() <= MAX_COPY;
                (marked, small)
            }
            None => (frame, false),
        }
    }
    /// Sends the copy if it can go now.
    pub(crate) fn copy(&mut self, frame: Bytes) {
        if self.copies.capacity() > 0 && self.budget.take(Instant::now(), frame.len()) {
            let _ = self.copies.try_send(frame);
        }
    }
}
async fn carry(
    lane: Arc<dyn Lane>,
    mut waiting: mpsc::Receiver<Bytes>,
    allowed: impl Fn() -> bool,
) {
    let mut open = false;
    loop {
        tokio::select! { biased;
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnOpen) => open = true,
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => break,
                _ => {}
            },
            frame = waiting.recv() => {
                // The connection ended, or may no longer show the screen.
                let Some(frame) = frame.filter(|_| allowed()) else { break };
                if open
                    && !matches!(
                        tokio::time::timeout(Duration::from_secs(1), lane.send(BytesMut::from(&frame[..]))).await,
                        Ok(Ok(()))
                    )
                {
                    break;
                }
            }
        }
    }
    let _ = lane.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_frame_is_numbered_in_front_of_its_picture_and_otherwise_unchanged() {
        let key = [
            &[0, 0, 0, 1, 0x67, 1, 2][..],
            &[0, 0, 0, 1, 0x68, 3],
            &[0, 0, 0, 1, 0x65, 9, 9],
        ]
        .concat();
        let (out, is_key) = marked(&key, 300).unwrap();
        assert!(is_key);
        let unit = out.len() - key.len();
        assert_eq!(&out[..13], &key[..13]);
        assert_eq!(&out[13 + unit..], &key[13..]);
        assert_eq!(&out[13..20], &[0, 0, 0, 1, 6, 5, 21]);
        assert_eq!(&out[20..36], &MARK);
        assert_eq!(
            &out[36..],
            &[&[0x80, 0x80, 0x80, 0x82, 0xac, 0x80][..], &key[13..]].concat()
        );
        // A three-byte start code at the very beginning.
        let (out, is_key) = marked(&[0, 0, 1, 0x41, 5], 1).unwrap();
        assert!(!is_key);
        assert_eq!(&out[out.len() - 5..], &[0, 0, 1, 0x41, 5]);
        assert!(marked(&[1, 2, 3, 4, 5], 1).is_none());
        assert!(marked(&[], 1).is_none());
    }
    #[test]
    fn copies_stay_within_their_bandwidth() {
        let start = Instant::now();
        let mut budget = Budget {
            left: BURST,
            at: start,
        };
        let sent = (0..600)
            .filter(|frame| budget.take(start + Duration::from_millis(frame * 16), 8000))
            .count();
        let limit = (BURST + 9.6 * BYTES_PER_SECOND) / 8000.0;
        assert!(sent as f64 <= limit && sent as f64 > limit * 0.9, "{sent}");
    }
    /// A channel that opens, then never finishes a send.
    struct Stuck(tokio::sync::Mutex<bool>);
    #[async_trait::async_trait]
    impl Lane for Stuck {
        async fn send_text(&self, _: &str) -> std::io::Result<()> {
            std::future::pending().await
        }
        async fn send(&self, _: BytesMut) -> std::io::Result<()> {
            std::future::pending().await
        }
        async fn poll(&self) -> Option<DataChannelEvent> {
            if std::mem::replace(&mut *self.0.lock().await, true) {
                std::future::pending().await
            } else {
                Some(DataChannelEvent::OnOpen)
            }
        }
        async fn close(&self) -> std::io::Result<()> {
            Ok(())
        }
    }
    #[tokio::test]
    async fn a_stuck_channel_drops_copies_and_never_holds_up_the_video() {
        let (copies, waiting) = mpsc::channel(2);
        tokio::spawn(carry(Arc::new(Stuck(false.into())), waiting, || true));
        let mut fast = FastFrames {
            copies,
            count: 0,
            budget: Budget {
                left: BURST,
                at: Instant::now(),
            },
        };
        for _ in 0..50 {
            let (frame, small) = fast.number(Zeroizing::new(vec![0, 0, 0, 1, 0x41, 5]));
            assert!(small);
            fast.copy(Bytes::copy_from_slice(&frame));
            tokio::task::yield_now().await;
        }
        assert_eq!(fast.count, 50);
    }
}
