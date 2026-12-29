//! H.264 on the processor with OpenH264 (ADR 0115). Graphics cards' encoders come later.
use openh264::{
    encoder::{
        BitRate, Encoder as Inner, EncoderConfig, FrameRate, FrameType, IntraFramePeriod,
        RateControlMode, SpsPpsStrategy, UsageType,
    },
    formats::YUVSlices,
    OpenH264API, Timestamp,
};

type Error = Box<dyn std::error::Error + Send + Sync>;
/// A connection sends a keyframe whenever its viewer asks; this one is only a safety net.
const KEYFRAME_SECONDS: u32 = 60;

pub struct EncodedFrame {
    pub bytes: Vec<u8>,
    pub timestamp: i64,
}

pub struct Encoder {
    inner: Inner,
    width: usize,
    height: usize,
    fps: u32,
    colors: (Vec<u8>, Vec<u8>),
}

impl Encoder {
    pub fn on_request(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self, Error> {
        Self::software_on_request(width, height, fps, bitrate)
    }
    pub fn software_on_request(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self, Error> {
        if width == 0
            || height == 0
            || width > 3840
            || height > 2160
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || !(1..=60).contains(&fps)
            || bitrate == 0
        {
            return Err("Invalid bounded encoder configuration".into());
        }
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .sps_pps_strategy(SpsPpsStrategy::ConstantId)
            .intra_frame_period(IntraFramePeriod::from_num_frames(fps * KEYFRAME_SECONDS))
            // Leaving a picture out would show an old one for longer; the bitrate is held by its quality.
            .skip_frames(false)
            // Neither exists for screens; the library would say so for every encoder.
            .adaptive_quantization(false)
            .background_detection(false);
        let quarter = (width * height / 4) as usize;
        Ok(Self {
            inner: Inner::with_api_config(OpenH264API::from_source(), config)?,
            width: width as usize,
            height: height as usize,
            fps,
            colors: (vec![0; quarter], vec![0; quarter]),
        })
    }
    pub fn is_hardware(&self) -> bool {
        false
    }
    pub fn force_keyframe(&mut self) {
        self.inner.force_intra_frame();
    }
    pub fn encode(&mut self, nv12: &[u8], index: u64) -> Result<Vec<EncodedFrame>, Error> {
        let light = self.width * self.height;
        if nv12.len() != light * 3 / 2 {
            return Err("Invalid NV12 frame".into());
        }
        for ((pair, blue), red) in nv12[light..]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(&mut self.colors.0)
            .zip(&mut self.colors.1)
        {
            (*blue, *red) = (pair[0], pair[1]);
        }
        let picture = YUVSlices::new(
            (&nv12[..light], &self.colors.0, &self.colors.1),
            (self.width, self.height),
            (self.width, self.width / 2, self.width / 2),
        );
        let millis = index * 1000 / u64::from(self.fps);
        let encoded = self
            .inner
            .encode_at(&picture, Timestamp::from_millis(millis))?;
        if matches!(encoded.frame_type(), FrameType::Skip | FrameType::Invalid) {
            return Ok(Vec::new());
        }
        let bytes = encoded.to_vec();
        Ok(if bytes.is_empty() {
            Vec::new()
        } else {
            vec![EncodedFrame {
                bytes,
                timestamp: millis as i64 * 10_000,
            }]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(bytes: &[u8], kind: u8) -> bool {
        bytes
            .windows(4)
            .any(|part| part[..3] == [0, 0, 1] && part[3] & 0x1f == kind)
    }

    #[test]
    fn it_starts_with_a_whole_picture_and_sends_one_again_when_asked() {
        let mut encoder = Encoder::software_on_request(320, 240, 30, 500_000).unwrap();
        let mut picture = vec![128; 320 * 240 * 3 / 2];
        let first = encoder.encode(&picture, 0).unwrap();
        assert!(has(&first[0].bytes, 7) && has(&first[0].bytes, 5));
        picture[..320].fill(20);
        let next = encoder.encode(&picture, 1).unwrap();
        assert!(!has(&next[0].bytes, 5));
        encoder.force_keyframe();
        let asked = encoder.encode(&picture, 2).unwrap();
        assert!(has(&asked[0].bytes, 7) && has(&asked[0].bytes, 5));
        assert!(encoder.encode(&picture[1..], 3).is_err());
    }
}
