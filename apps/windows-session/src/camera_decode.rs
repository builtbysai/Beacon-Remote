//! Decodes the viewer's camera (roadmap M6, ADR 0073) with Windows' own H.264 decoder into NV12 frames of the size the
//! viewer announced. The size in the video's own header is read and checked first: Windows' decoder accepts a picture
//! of another size without saying so. Runs in the owner's session program, never in the camera service.
use crate::camera_wire::{MAX_HEIGHT, MAX_WIDTH};
use crate::encoder::{media_type, Runtime};
use std::mem::ManuallyDrop;
use windows::Win32::{Media::MediaFoundation::*, System::Com::*};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// How the decoder lays out its output: whole macroblocks, with the picture itself in the top left.
struct Layout {
    stride: usize,
    rows: usize,
}

pub struct Decoder {
    transform: IMFTransform,
    width: usize,
    height: usize,
    layout: Option<Layout>,
    /// A header with the announced size has been seen; nothing is decoded before that.
    started: bool,
    // The transform above is dropped before Media Foundation shuts down.
    _runtime: Runtime,
}

impl Decoder {
    pub fn new(width: u16, height: u16) -> Result<Self, Error> {
        if !(16..=MAX_WIDTH).contains(&width)
            || !(16..=MAX_HEIGHT).contains(&height)
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
        {
            return Err("Camera size out of range".into());
        }
        let runtime = Runtime::start()?;
        let transform: IMFTransform =
            unsafe { CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)? };
        unsafe {
            transform.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let input = media_type(width.into(), height.into(), 30, &MFVideoFormat_H264)?;
            transform.SetInputType(0, &input, 0)?;
        }
        let mut decoder = Self {
            transform,
            width: width.into(),
            height: height.into(),
            layout: None,
            started: false,
            _runtime: runtime,
        };
        decoder.choose_output()?;
        unsafe {
            decoder
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            decoder
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(decoder)
    }

    /// Accepts NV12 output only when its size is the announced one, rounded up to whole macroblocks.
    fn choose_output(&mut self) -> Result<(), Error> {
        for index in 0..16 {
            let format = unsafe { self.transform.GetOutputAvailableType(0, index)? };
            if unsafe { format.GetGUID(&MF_MT_SUBTYPE)? } != MFVideoFormat_NV12 {
                continue;
            }
            let size = unsafe { format.GetUINT64(&MF_MT_FRAME_SIZE)? };
            let (width, rows) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
            if width < self.width
                || rows < self.height
                || width > self.width.next_multiple_of(16)
                || rows > self.height.next_multiple_of(16)
            {
                return Err("Camera picture is not the announced size".into());
            }
            let stride = unsafe { format.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                .map_or(width, |stride| stride as usize);
            if stride < width || stride > 4096 {
                return Err("Camera picture has an invalid stride".into());
            }
            unsafe { self.transform.SetOutputType(0, &format, 0)? };
            self.layout = Some(Layout { stride, rows });
            return Ok(());
        }
        Err("The H.264 decoder offers no NV12 output".into())
    }

    /// One encoded frame in, the decoded NV12 frames it completed out (normally one).
    pub fn decode(&mut self, h264: &[u8], time_ms: u32) -> Result<Vec<Vec<u8>>, Error> {
        if h264.is_empty() {
            return Err("Empty camera frame".into());
        }
        for unit in units(h264) {
            if unit.first().is_some_and(|kind| kind & 0x1f == 7) {
                if picture_size(unit) != Some((self.width, self.height)) {
                    return Err("Camera picture is not the announced size".into());
                }
                self.started = true;
            }
        }
        if !self.started {
            return Err("Camera video starts without a header".into());
        }
        unsafe {
            let buffer = MFCreateMemoryBuffer(u32::try_from(h264.len())?)?;
            let mut pointer = std::ptr::null_mut();
            buffer.Lock(&mut pointer, None, None)?;
            // The buffer was made with exactly this length.
            std::ptr::copy_nonoverlapping(h264.as_ptr(), pointer, h264.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(h264.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(i64::from(time_ms) * 10_000)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        let mut frames = Vec::new();
        for _ in 0..8 {
            match self.take_output()? {
                Output::Frame(frame) => frames.push(frame),
                Output::Changed => {}
                Output::NeedInput => return Ok(frames),
            }
        }
        Err("Camera decoder exceeded bounded output polling".into())
    }

    fn take_output(&mut self) -> Result<Output, Error> {
        let info = unsafe { self.transform.GetOutputStreamInfo(0)? };
        if info.cbSize > 8 * 1024 * 1024 {
            return Err("Camera decoder output exceeds its budget".into());
        }
        let sample = if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
            let sample = unsafe { MFCreateSample()? };
            unsafe { sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)? };
            Some(sample)
        } else {
            None
        };
        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0;
        let result = unsafe {
            self.transform
                .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status)
        };
        // Own both returned references whether or not it worked, so polling cannot leak them.
        let sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
        drop(unsafe { ManuallyDrop::take(&mut output.pEvents) });
        if let Err(error) = result {
            if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                return Ok(Output::NeedInput);
            }
            if error.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                self.choose_output()?;
                return Ok(Output::Changed);
            }
            return Err(error.into());
        }
        let sample = sample.ok_or("Camera decoder produced no sample")?;
        let layout = self.layout.as_ref().ok_or("Camera output has no format")?;
        let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
        let mut pointer = std::ptr::null_mut();
        let mut length = 0;
        unsafe { buffer.Lock(&mut pointer, None, Some(&mut length))? };
        // Locked until the copy below is done; `length` is what the decoder filled.
        let bytes = unsafe { std::slice::from_raw_parts(pointer, length as usize) };
        let frame = crop(bytes, layout, self.width, self.height);
        unsafe { buffer.Unlock()? };
        Ok(Output::Frame(frame?))
    }
}

enum Output {
    Frame(Vec<u8>),
    Changed,
    NeedInput,
}

/// The parts of an Annex B stream, without their start codes.
fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = stream
        .windows(3)
        .enumerate()
        .filter(|(_, code)| *code == [0, 0, 1])
        .map(|(at, _)| at + 3)
        .peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        let end = starts.peek().map_or(stream.len(), |next| next - 3);
        Some(&stream[start..end])
    })
}

/// Bits of an H.264 header, most significant first, with the escape bytes (the 3 in 0 0 3) taken out.
struct Bits {
    bytes: Vec<u8>,
    at: usize,
}

impl Bits {
    fn new(unit: &[u8]) -> Self {
        let mut bytes = Vec::with_capacity(unit.len());
        let mut zeros = 0;
        for &byte in unit {
            if zeros >= 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            bytes.push(byte);
        }
        Self { bytes, at: 0 }
    }
    fn bit(&mut self) -> Option<usize> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }
    /// An Exp-Golomb number; one longer than 16 bits has no place in a camera's header.
    fn number(&mut self) -> Option<usize> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 16 {
                return None;
            }
        }
        let mut value = 1;
        for _ in 0..zeros {
            value = value << 1 | self.bit()?;
        }
        Some(value - 1)
    }
}

/// The picture size a sequence header describes. Only what the viewer is asked to send is understood (Baseline,
/// progressive); anything else is `None` and so refused.
fn picture_size(header: &[u8]) -> Option<(usize, usize)> {
    if *header.get(1)? != 66 {
        return None;
    }
    let mut bits = Bits::new(header.get(4..)?);
    bits.number()?; // Header number.
    bits.number()?; // Frame counter length.
    match bits.number()? {
        0 => drop(bits.number()?),
        2 => {}
        _ => return None,
    }
    bits.number()?; // Reference frames.
    bits.bit()?;
    let width = (bits.number()? + 1) * 16;
    let height = (bits.number()? + 1) * 16;
    if bits.bit()? != 1 {
        return None; // Interlaced.
    }
    bits.bit()?;
    if bits.bit()? == 0 {
        return Some((width, height));
    }
    let (left, right) = (bits.number()?, bits.number()?);
    let (top, bottom) = (bits.number()?, bits.number()?);
    // The picture is taken from the top left corner.
    if left != 0 || top != 0 {
        return None;
    }
    Some((
        width.checked_sub(right * 2)?,
        height.checked_sub(bottom * 2)?,
    ))
}

/// The picture without the decoder's padding: `height` rows of brightness, then half as many of colour.
fn crop(bytes: &[u8], layout: &Layout, width: usize, height: usize) -> Result<Vec<u8>, Error> {
    if bytes.len() < layout.stride * (layout.rows + layout.rows / 2) {
        return Err("Camera decoder returned a short frame".into());
    }
    let mut frame = Vec::with_capacity(width * height * 3 / 2);
    for row in (0..height).chain(layout.rows..layout.rows + height / 2) {
        frame.extend_from_slice(&bytes[row * layout.stride..][..width]);
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::Encoder;

    /// A picture whose rows get brighter downwards, so a wrong stride or crop is visible.
    fn picture(width: usize, height: usize) -> Vec<u8> {
        let mut nv12 = vec![128u8; width * height * 3 / 2];
        for (row, line) in nv12[..width * height].chunks_mut(width).enumerate() {
            line.fill(40 + (row * 160 / height) as u8);
        }
        nv12
    }

    #[test]
    fn a_camera_frame_survives_encoding_and_decoding_at_its_own_size() {
        // 720 is not a whole number of macroblocks: the decoder pads it to 736 rows.
        for (width, height) in [(1280u16, 720u16), (640, 480)] {
            let source = picture(width.into(), height.into());
            let mut encoder =
                Encoder::software(width.into(), height.into(), 30, 1_500_000).unwrap();
            let mut decoder = Decoder::new(width, height).unwrap();
            let mut decoded = Vec::new();
            for index in 0..10 {
                for packet in encoder.encode(&source, index).unwrap() {
                    decoded.extend(decoder.decode(&packet.bytes, index as u32 * 33).unwrap());
                }
            }
            assert!(decoded.len() >= 8, "low latency: {} of 10", decoded.len());
            let last = decoded.last().unwrap();
            assert_eq!(last.len(), source.len());
            let worst = last
                .iter()
                .zip(&source)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(worst < 24, "worst difference {worst}");
        }
    }

    #[test]
    fn a_picture_that_is_not_the_announced_size_is_refused() {
        let mut encoder = Encoder::software(1280, 720, 30, 1_500_000).unwrap();
        let mut decoder = Decoder::new(640, 480).unwrap();
        let mut packets = 0;
        for index in 0..4 {
            for packet in encoder.encode(&picture(1280, 720), index).unwrap() {
                packets += 1;
                assert!(decoder.decode(&packet.bytes, index as u32 * 33).is_err());
            }
        }
        assert!(packets > 0);
        assert!(Decoder::new(1920, 1080).is_err());
    }

    #[test]
    fn the_size_is_read_from_the_headers_chrome_sends() {
        // Chrome 159 on Windows, codec avc1.42001f: graphics card, then software, at each size.
        for (header, size) in [
            ("6742001f8b64814016e9b8086808268221192000", (1280, 720)),
            ("6742c01f8c6805005ba6a021a020f08846a0", (1280, 720)),
            ("6742001e8b648280f69b80868082682211920000", (640, 480)),
            ("6742c01e8c680a03da6a021a020f08846a", (640, 480)),
        ] {
            let bytes: Vec<u8> = (0..header.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&header[at..at + 2], 16).unwrap())
                .collect();
            assert_eq!(picture_size(&bytes), Some(size), "{header}");
        }
    }

    #[test]
    fn rubbish_is_not_a_picture_and_does_not_break_the_decoder() {
        let mut decoder = Decoder::new(640, 480).unwrap();
        assert!(decoder.decode(&[], 0).is_err());
        let rubbish: Vec<u8> = (0..20_000u32).map(|n| (n * 31 % 251) as u8).collect();
        assert!(decoder.decode(&rubbish, 0).is_err());
        // Cut-off and endless headers are refused, not read past.
        for header in [
            &[0x67][..],
            &[0x67, 66, 0, 31],
            &[0x67, 66, 0, 31, 0, 0, 0, 0, 0],
        ] {
            assert_eq!(picture_size(header), None);
        }
    }
}
