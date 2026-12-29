//! What a program learns from its viewer's reports: that the viewer lost the picture and asks for a whole one (PLI or
//! FIR), and how far behind the way to it is.
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// Follows the picture's packets to the viewer. Each report names the newest one that arrived. Those come back the free
/// way, so a full line shows within a second; a measured round trip has to wait in the queue it is meant to discover.
pub struct Path {
    ssrc: u32,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    newest: Option<u16>,
    /// Sent and not known to have arrived: number, when, and everything sent up to and with it.
    waiting: VecDeque<(u16, Instant, u64)>,
    sent: u64,
    /// What had arrived by each of the last reports.
    arrived: VecDeque<(Instant, u64)>,
    /// The least a packet ever needed to be reported: the way there and back.
    quickest: Option<Duration>,
    behind: Option<Instant>,
    carried: Option<u32>,
}
/// More packets than this are never on their way.
const MOST_WAITING: usize = 16_384;
impl Path {
    /// The oldest packet still missing may be this much older than usual.
    const LATE: Duration = Duration::from_millis(350);
    /// A few lost packets at the end of a picture are not a full line.
    const FEW: u64 = 8_000;
    /// Without a new report for this long, waiting for one would help nobody.
    const SILENT: Duration = Duration::from_secs(3);

    pub fn new(ssrc: u32) -> Arc<Self> {
        Arc::new(Self {
            ssrc,
            state: Mutex::default(),
        })
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn sent(&self, number: u16, bytes: usize, now: Instant) {
        let mut state = self.state();
        // One that is sent again has an old number.
        if state.newest.is_some_and(|newest| !after(number, newest)) {
            return;
        }
        state.newest = Some(number);
        state.sent += bytes as u64;
        let upto = state.sent;
        state.waiting.push_back((number, now, upto));
        if state.waiting.len() > MOST_WAITING {
            state.waiting.pop_front();
        }
    }
    fn reported(&self, newest: u16, now: Instant) {
        let mut state = self.state();
        let mut last = None;
        while let Some(&(number, at, upto)) = state.waiting.front() {
            if after(number, newest) {
                break;
            }
            last = Some((at, upto));
            state.waiting.pop_front();
        }
        if let Some((at, upto)) = last {
            let took = now.duration_since(at);
            state.quickest = Some(state.quickest.map_or(took, |least| least.min(took)));
            state.arrived.push_back((now, upto));
        } else if let Some(&(_, upto)) = state.arrived.back() {
            state.arrived.push_back((now, upto));
        }
        while state.arrived.len() > 2
            && now.duration_since(state.arrived[1].0) >= Duration::from_millis(500)
        {
            state.arrived.pop_front();
        }
        let arrived = state.arrived.back().map_or(0, |(_, upto)| *upto);
        let usual = state.quickest.unwrap_or_default();
        let late = state
            .waiting
            .front()
            .is_some_and(|(_, at, _)| now.duration_since(*at) > usual + Self::LATE);
        if !late || state.sent - arrived < Self::FEW {
            state.behind = None;
            return;
        }
        state.behind = Some(now);
        if let Some(&(since, from)) = state.arrived.front() {
            let seconds = now.duration_since(since).as_secs_f64();
            if seconds >= 0.3 {
                state.carried = Some(((arrived - from) as f64 * 8.0 / seconds) as u32);
            }
        }
    }
    /// The line is full: another picture would only wait behind the others.
    pub fn is_behind(&self, now: Instant) -> bool {
        self.state()
            .behind
            .is_some_and(|at| now.duration_since(at) < Self::SILENT)
    }
    /// What the line carried, in bits per second, once for each time it was found full.
    pub fn take_carried(&self) -> Option<u32> {
        self.state().carried.take()
    }
    /// Whether everything sent until then has arrived or was lost, as far as anybody can still tell.
    pub fn is_through(&self, sent: Instant, now: Instant) -> bool {
        now.duration_since(sent) >= Self::SILENT
            || self
                .state()
                .waiting
                .front()
                .is_none_or(|(_, at, _)| *at > sent)
    }
}
/// Whether a packet number comes after another; they start over at 65536.
fn after(number: u16, other: u16) -> bool {
    number != other && number.wrapping_sub(other) < 0x8000
}

/// Marks the viewer's keyframe requests for the program (inbound RTCP otherwise stops at the interceptors) and lets
/// everything else through untouched. Last in the chain, so the NACK responder and reports still see all of it. On the
/// way it tells the `Path` what was sent and what arrived.
pub struct Feedback {
    path: Arc<Path>,
    read: VecDeque<rtc::interceptor::TaggedPacket>,
    write: VecDeque<rtc::interceptor::TaggedPacket>,
}
impl Feedback {
    pub fn new(path: Arc<Path>) -> Self {
        Self {
            path,
            read: VecDeque::new(),
            write: VecDeque::new(),
        }
    }
    fn reports(&self, packets: &[Box<dyn rtc::rtcp::Packet>]) {
        for packet in packets {
            let packet = packet.as_any();
            let reports = packet
                .downcast_ref::<rtc::rtcp::receiver_report::ReceiverReport>()
                .map(|report| &report.reports)
                .or_else(|| {
                    packet
                        .downcast_ref::<rtc::rtcp::sender_report::SenderReport>()
                        .map(|report| &report.reports)
                });
            for report in reports.into_iter().flatten() {
                if report.ssrc == self.path.ssrc {
                    self.path
                        .reported(report.last_sequence_number as u16, Instant::now());
                }
            }
        }
    }
}
pub fn is_keyframe_request(packet: &dyn rtc::rtcp::Packet) -> bool {
    let payload = packet.as_any();
    payload.is::<rtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication>()
        || payload.is::<rtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest>()
}
impl rtc::sansio::Protocol<rtc::interceptor::TaggedPacket, rtc::interceptor::TaggedPacket, ()>
    for Feedback
{
    type Rout = rtc::interceptor::TaggedPacket;
    type Wout = rtc::interceptor::TaggedPacket;
    type Eout = ();
    type Error = rtc::shared::error::Error;
    type Time = Instant;
    fn handle_read(
        &mut self,
        mut message: rtc::interceptor::TaggedPacket,
    ) -> Result<(), Self::Error> {
        if let rtc::interceptor::Packet::Rtcp(packets) = &message.message.packet {
            self.reports(packets);
            let requests: Vec<Box<dyn rtc::rtcp::Packet>> = packets
                .iter()
                .filter(|packet| is_keyframe_request(packet.as_ref()))
                .cloned()
                .collect();
            if requests.is_empty() {
                return Ok(());
            }
            message.message.packet = rtc::interceptor::Packet::Rtcp(requests);
            message
                .message
                .add(rtc::interceptor::Attribute::DeliverToApplication);
        }
        self.read.push_back(message);
        Ok(())
    }
    fn poll_read(&mut self) -> Option<Self::Rout> {
        self.read.pop_front()
    }
    fn handle_write(&mut self, message: rtc::interceptor::TaggedPacket) -> Result<(), Self::Error> {
        if let rtc::interceptor::Packet::Rtp(packet) = &message.message.packet {
            if packet.header.ssrc == self.path.ssrc {
                self.path.sent(
                    packet.header.sequence_number,
                    packet.payload.len(),
                    Instant::now(),
                );
            }
        }
        self.write.push_back(message);
        Ok(())
    }
    fn poll_write(&mut self) -> Option<Self::Wout> {
        self.write.pop_front()
    }
}
impl rtc::interceptor::Interceptor for Feedback {
    fn bind_local_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn unbind_local_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn bind_remote_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn unbind_remote_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that carries `rate` bits per second, fed with 1200 byte packets; the viewer reports every 500 ms.
    fn line(path: &Path, start: Instant, from: u16, packets: u16, rate: f64, seconds: u64) {
        for step in 0..packets {
            path.sent(from.wrapping_add(step), 1200, start);
        }
        let each = 1200.0 * 8.0 / rate;
        for half in 1..=seconds * 2 {
            let at = half as f64 / 2.0;
            let through = ((at / each) as u16).min(packets);
            if through > 0 {
                path.reported(
                    from.wrapping_add(through - 1),
                    start + Duration::from_secs_f64(at + 0.02),
                );
            }
        }
    }
    #[test]
    fn a_full_line_is_seen_with_what_it_carries_and_over_once_it_is_empty() {
        let start = Instant::now();
        let path = Path::new(7);
        // 240 KB at 1 Mbit/s are on their way for 1.9 s. The numbers start over in the middle.
        line(&path, start, 65_500, 200, 1_000_000.0, 1);
        let now = start + Duration::from_millis(1100);
        assert!(path.is_behind(now));
        assert!(!path.is_through(start, now));
        let carried = path.take_carried().unwrap();
        assert!((800_000..1_200_000).contains(&carried), "{carried}");
        assert_eq!(path.take_carried(), None, "said once");
        path.reported(65_500u16.wrapping_add(199), start + Duration::from_secs(2));
        assert!(!path.is_behind(start + Duration::from_secs(2)));
        assert!(path.is_through(start, start + Duration::from_secs(2)));
    }
    #[test]
    fn a_good_line_a_long_one_and_a_few_lost_packets_are_not_full() {
        let start = Instant::now();
        let path = Path::new(7);
        line(&path, start, 0, 200, 50_000_000.0, 2);
        assert!(!path.is_behind(start + Duration::from_secs(2)));
        // Every packet needs 600 ms to be reported, all the time.
        let long = Path::new(7);
        for step in 0..100u16 {
            long.sent(
                step,
                1200,
                start + Duration::from_millis(u64::from(step) * 20),
            );
            if step >= 30 {
                let now = start + Duration::from_millis(u64::from(step) * 20);
                long.reported(step - 30, now);
                assert!(!long.is_behind(now));
            }
        }
        // The end of a picture got lost, and nothing followed.
        let lost = Path::new(7);
        line(&lost, start, 0, 10, 50_000_000.0, 1);
        lost.sent(10, 1200, start + Duration::from_secs(1));
        lost.reported(9, start + Duration::from_secs(3));
        assert!(!lost.is_behind(start + Duration::from_secs(3)));
        assert_eq!(lost.take_carried(), None);
    }
    #[test]
    fn packets_sent_again_change_nothing_and_silence_ends_the_wait() {
        let start = Instant::now();
        let path = Path::new(7);
        line(&path, start, 0, 200, 1_000_000.0, 1);
        path.sent(3, 1200, start + Duration::from_secs(1));
        assert_eq!(path.state().newest, Some(199));
        assert!(path.is_behind(start + Duration::from_secs(2)));
        assert!(!path.is_behind(start + Duration::from_secs(5)));
    }
}
