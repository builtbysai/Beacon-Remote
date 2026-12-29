//! Lets a program hear when its viewer has lost the picture and asks for a whole one (PLI or FIR).
use std::time::Instant;

/// Marks the viewer's keyframe requests for the program (inbound RTCP otherwise stops at the interceptors) and lets
/// everything else through untouched. Last in the chain, so the NACK responder and reports still see all of it.
#[derive(Default)]
pub struct KeyframeRequests {
    read: std::collections::VecDeque<rtc::interceptor::TaggedPacket>,
    write: std::collections::VecDeque<rtc::interceptor::TaggedPacket>,
}
pub fn is_keyframe_request(packet: &dyn rtc::rtcp::Packet) -> bool {
    let payload = packet.as_any();
    payload.is::<rtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication>()
        || payload.is::<rtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest>()
}
impl rtc::sansio::Protocol<rtc::interceptor::TaggedPacket, rtc::interceptor::TaggedPacket, ()>
    for KeyframeRequests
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
        self.write.push_back(message);
        Ok(())
    }
    fn poll_write(&mut self) -> Option<Self::Wout> {
        self.write.pop_front()
    }
}
impl rtc::interceptor::Interceptor for KeyframeRequests {
    fn bind_local_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn unbind_local_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn bind_remote_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
    fn unbind_remote_stream(&mut self, _info: &rtc::interceptor::StreamInfo) {}
}
