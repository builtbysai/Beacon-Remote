//! In-memory Media Foundation H.264 spike. No capture, files or network.
use std::{
    mem::ManuallyDrop,
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{
        Graphics::{
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC},
        },
        Media::MediaFoundation::*,
        System::{Com::*, Variant::VARIANT},
    },
};

type Error = Box<dyn std::error::Error + Send + Sync>;
const MAX_PACKET: u32 = 4 * 1024 * 1024;
/// How often a keyframe comes by itself, in seconds. A keyframe is hundreds of times the size of a small change (a still
/// Full HD page of text: 190 KB against 400 bytes), so each one makes that moment's picture arrive late.
const KEYFRAME_SECONDS: u32 = 1;
/// The same for a connection that sends one whenever its viewer asks: only a safety net.
const REQUESTED_KEYFRAME_SECONDS: u32 = 60;

pub(crate) struct Runtime;
impl Runtime {
    pub(crate) fn start() -> Result<Self, Error> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(error.into());
            }
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub struct EncodedFrame {
    pub bytes: Vec<u8>,
    pub timestamp: i64,
}

/// What an encoder that reads textures works on.
struct Graphics {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Where a picture that is in memory goes on its way to the card: written here, then copied to the second.
    upload: Option<(ID3D11Texture2D, ID3D11Texture2D)>,
    _manager: IMFDXGIDeviceManager,
}

pub struct Encoder {
    transform: IMFTransform,
    // Set for a hardware (asynchronous) transform: its work is driven by events, not by polling output.
    events: Option<IMFMediaEventGenerator>,
    need_input: u32,
    width: u32,
    height: u32,
    fps: u32,
    /// The next frame must be a keyframe: a hardware encoder's own first keyframe went out with its proof-of-life
    /// frames, which nobody receives, and a viewer can show nothing until a keyframe arrives.
    keyframe_next: bool,
    /// Set for an encoder that takes its pictures as textures of this graphics device.
    graphics: Option<Graphics>,
    // COM objects above are dropped before shutting down the runtime.
    _runtime: Runtime,
}

impl Encoder {
    /// The graphics card's H.264 encoder when it works (far less CPU), otherwise the inbox software one.
    /// `BEACON_SOFTWARE_ENCODER=1` forces software.
    pub fn new(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self, Error> {
        Self::open(width, height, fps, bitrate, KEYFRAME_SECONDS)
    }

    /// `new` for a connection that passes on its viewer's keyframe requests (`force_keyframe`): no large periodic
    /// keyframes in between.
    pub fn on_request(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self, Error> {
        Self::open(width, height, fps, bitrate, REQUESTED_KEYFRAME_SECONDS)
    }

    /// The graphics card's encoder reading NV12 textures of `device` (`encode_texture`), so a picture made on the card
    /// is never copied out to memory and back. An error where the card's encoder cannot do that.
    pub fn on_device(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self, Error> {
        if std::env::var_os("BEACON_SOFTWARE_ENCODER").is_some() {
            return Err("software encoding was asked for".into());
        }
        Self::hardware(
            width,
            height,
            fps,
            bitrate,
            REQUESTED_KEYFRAME_SECONDS,
            Some(device),
        )
    }

    fn open(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        keyframe_seconds: u32,
    ) -> Result<Self, Error> {
        if std::env::var_os("BEACON_SOFTWARE_ENCODER").is_none() {
            match Self::hardware(width, height, fps, bitrate, keyframe_seconds, None) {
                Ok(encoder) => return Ok(encoder),
                Err(error) => {
                    println!("Hardware H.264 encoder unavailable ({error}); using software.")
                }
            }
        }
        Self::inbox(width, height, fps, bitrate, keyframe_seconds)
    }

    fn check(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<(), Error> {
        if width == 0
            || height == 0
            || width > 3840
            || height > 2160
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || fps == 0
            || fps > 60
            || bitrate == 0
        {
            return Err("Invalid bounded encoder configuration".into());
        }
        Ok(())
    }

    pub fn software(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self, Error> {
        Self::inbox(width, height, fps, bitrate, KEYFRAME_SECONDS)
    }

    /// `software`, as `on_request` is to `new`.
    pub fn software_on_request(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self, Error> {
        Self::inbox(width, height, fps, bitrate, REQUESTED_KEYFRAME_SECONDS)
    }

    fn inbox(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        keyframe_seconds: u32,
    ) -> Result<Self, Error> {
        Self::check(width, height, fps, bitrate)?;
        let runtime = Runtime::start()?;
        // Explicit inbox software MFT.
        let transform: IMFTransform =
            unsafe { CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)? };
        unsafe {
            transform.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let codec: ICodecAPI = transform.cast()?;
            codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))?;
            codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32))?;
            codec.SetValue(
                &CODECAPI_AVEncMPVGOPSize,
                &VARIANT::from(fps * keyframe_seconds),
            )?;
            let output = media_type(width, height, fps, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, 66)?; // H.264 Baseline: no B frames.
            transform.SetOutputType(0, &output, 0)?;
            let input = media_type(width, height, fps, &MFVideoFormat_NV12)?;
            transform.SetInputType(0, &input, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(Self {
            transform,
            events: None,
            need_input: 0,
            width,
            height,
            fps,
            keyframe_next: false,
            graphics: None,
            _runtime: runtime,
        })
    }

    /// The first hardware H.264 encoder, proven by encoding a few blank frames before it is trusted.
    fn hardware(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        keyframe_seconds: u32,
        device: Option<&ID3D11Device>,
    ) -> Result<Self, Error> {
        Self::check(width, height, fps, bitrate)?;
        let runtime = Runtime::start()?;
        let manager = device.map(device_manager).transpose()?;
        let input_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let output_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let transform: IMFTransform = unsafe {
            let mut pointer = std::ptr::null_mut();
            let mut count = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&input_type),
                Some(&output_type),
                &mut pointer,
                &mut count,
            )?;
            if count == 0 || pointer.is_null() {
                return Err("no hardware encoder".into());
            }
            let mut found = None;
            for activation in std::slice::from_raw_parts_mut(pointer, count as usize) {
                if let Some(activation) = activation.take() {
                    if found.is_none() {
                        found = activation
                            .ActivateObject::<IMFTransform>()
                            .ok()
                            // With two graphics cards, the one whose encoder takes pictures of `device`.
                            .filter(|transform| {
                                manager.as_ref().is_none_or(|manager| {
                                    takes_textures(transform, manager).unwrap_or(false)
                                })
                            });
                    }
                }
            }
            CoTaskMemFree(Some(pointer.cast()));
            found.ok_or("hardware encoder could not be activated")?
        };
        unsafe {
            let attributes = transform.GetAttributes()?;
            if attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
                return Err("hardware encoder is not asynchronous".into());
            }
            attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let codec: ICodecAPI = transform.cast()?;
            let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
            let _ = codec.SetValue(
                &CODECAPI_AVEncMPVGOPSize,
                &VARIANT::from(fps * keyframe_seconds),
            );
            let _ = codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(0u32));
            let _ = codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate));
            let output = media_type(width, height, fps, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, 66)?;
            transform.SetOutputType(0, &output, 0)?;
            let input = media_type(width, height, fps, &MFVideoFormat_NV12)?;
            transform.SetInputType(0, &input, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        let events: IMFMediaEventGenerator = transform.cast()?;
        let mut encoder = Self {
            transform,
            events: Some(events),
            need_input: 0,
            width,
            height,
            fps,
            keyframe_next: false,
            graphics: device
                .zip(manager)
                .map(|(device, manager)| -> Result<_, Error> {
                    Ok(Graphics {
                        device: device.clone(),
                        context: unsafe { device.GetImmediateContext()? },
                        upload: None,
                        _manager: manager,
                    })
                })
                .transpose()?,
            _runtime: runtime,
        };
        // Proof of life: a few blank frames must come back as H.264 promptly, or this device is not used.
        let blank = vec![128u8; (width * height * 3 / 2) as usize];
        let mut produced = 0;
        for index in 0..6 {
            produced += encoder.encode(&blank, index)?.len();
        }
        if produced == 0 {
            return Err("hardware encoder produced no output".into());
        }
        // Its keyframe went out with the blank frames: the first real frame starts the picture instead.
        encoder.keyframe_next = true;
        Ok(encoder)
    }

    /// The graphics device whose textures `encode_texture` takes.
    pub fn device(&self) -> Option<&ID3D11Device> {
        self.graphics.as_ref().map(|graphics| &graphics.device)
    }

    pub fn is_hardware(&self) -> bool {
        self.events.is_some()
    }

    /// Goes on at another bitrate without starting over; false when this encoder cannot do that.
    pub fn set_bitrate(&mut self, bitrate: u32) -> bool {
        self.transform
            .cast::<ICodecAPI>()
            .and_then(|codec| unsafe {
                codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate))
            })
            .is_ok()
    }

    /// Makes the next frame a keyframe, which a viewer can start showing from (a fresh picture, a lost frame).
    pub fn force_keyframe(&mut self) {
        self.keyframe_next = true;
    }

    /// Handles whatever the hardware encoder has announced: it wants input, or has output to collect.
    fn pump_events(&mut self, frames: &mut Vec<EncodedFrame>) -> Result<(), Error> {
        let Some(events) = self.events.clone() else {
            return Ok(());
        };
        for _ in 0..64 {
            let event = unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            let event = match event {
                Ok(event) => event,
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            let kind = unsafe { event.GetType()? };
            if kind == METransformNeedInput.0 as u32 {
                self.need_input += 1;
            } else if kind == METransformHaveOutput.0 as u32 {
                if let Some(frame) = self.take_output()? {
                    frames.push(frame);
                }
            } else if kind == MEError.0 as u32 {
                return Err("hardware encoder reported an error".into());
            }
        }
        Ok(())
    }

    fn encode_hardware(&mut self, sample: &IMFSample) -> Result<Vec<EncodedFrame>, Error> {
        let mut frames = Vec::new();
        // The encoder says when it can take a frame.
        let waited = Instant::now();
        while self.need_input == 0 {
            self.pump_events(&mut frames)?;
            if self.need_input == 0 {
                if waited.elapsed() > Duration::from_millis(250) {
                    return Err("hardware encoder stopped asking for frames".into());
                }
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        unsafe { self.transform.ProcessInput(0, sample, 0)? };
        self.need_input -= 1;
        // Hardware usually answers within a few milliseconds; wait briefly so the frame leaves with its own tick.
        let started = Instant::now();
        while frames.is_empty() && started.elapsed() < Duration::from_millis(40) {
            self.pump_events(&mut frames)?;
            if frames.is_empty() {
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        Ok(frames)
    }

    pub fn encode(&mut self, nv12: &[u8], index: u64) -> Result<Vec<EncodedFrame>, Error> {
        let required = u64::from(self.width) * u64::from(self.height) * 3 / 2;
        if nv12.len() as u64 != required || index > i64::MAX as u64 / 10_000_000 {
            return Err("Invalid frame length or timestamp".into());
        }
        if let Some(graphics) = self.graphics.as_mut() {
            let texture = graphics.upload(nv12, self.width, self.height)?;
            return self.encode_texture(&texture, index);
        }
        unsafe {
            let buffer = MFCreateMemoryBuffer(nv12.len() as u32)?;
            let mut pointer = std::ptr::null_mut();
            buffer.Lock(&mut pointer, None, None)?;
            // The owned allocation is exactly nv12.len(); no pointer escapes Lock.
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), pointer, nv12.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(nv12.len() as u32)?;
            self.submit(&buffer, index)
        }
    }

    /// Encodes an NV12 texture of the device given to `on_device`, at the encoder's size. It returns once the frame is
    /// encoded, or after 40 ms without an answer; the caller must not draw into the texture while a frame is owed.
    pub fn encode_texture(
        &mut self,
        nv12: &ID3D11Texture2D,
        index: u64,
    ) -> Result<Vec<EncodedFrame>, Error> {
        if self.graphics.is_none() || index > i64::MAX as u64 / 10_000_000 {
            return Err("This encoder takes no textures".into());
        }
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            self.submit(&buffer, index)
        }
    }

    unsafe fn submit(
        &mut self,
        buffer: &IMFMediaBuffer,
        index: u64,
    ) -> Result<Vec<EncodedFrame>, Error> {
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(buffer)?;
            sample.SetSampleTime(index as i64 * 10_000_000 / i64::from(self.fps))?;
            sample.SetSampleDuration(10_000_000 / i64::from(self.fps))?;
            if std::mem::take(&mut self.keyframe_next) {
                // Best effort: an encoder that ignores it still sends its periodic keyframes.
                if let Ok(codec) = self.transform.cast::<ICodecAPI>() {
                    let _ = codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
            }
            if self.events.is_some() {
                return self.encode_hardware(&sample);
            }
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        self.receive()
    }

    pub fn drain(&mut self) -> Result<Vec<EncodedFrame>, Error> {
        if self.events.is_some() {
            // An asynchronous encoder is drained by command, then its remaining output is collected.
            unsafe {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?
            };
            let mut frames = Vec::new();
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(500) {
                self.pump_events(&mut frames)?;
                std::thread::sleep(Duration::from_millis(2));
            }
            return Ok(frames);
        }
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        self.receive()
    }

    fn receive(&mut self) -> Result<Vec<EncodedFrame>, Error> {
        let mut frames = Vec::new();
        // Bound output work and memory even if a platform codec misbehaves.
        for _ in 0..8 {
            match self.take_output()? {
                Some(frame) => frames.push(frame),
                None => return Ok(frames),
            }
        }
        Err("Encoder exceeded bounded output polling".into())
    }

    /// One encoded frame, or None when the encoder needs more input.
    fn take_output(&mut self) -> Result<Option<EncodedFrame>, Error> {
        {
            let info = unsafe { self.transform.GetOutputStreamInfo(0)? };
            let size = info.cbSize.max(1024 * 1024);
            if size > MAX_PACKET {
                return Err("Encoder output exceeds packet budget".into());
            }
            let supplied = if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let sample = unsafe { MFCreateSample()? };
                let buffer = unsafe { MFCreateMemoryBuffer(size)? };
                unsafe {
                    sample.AddBuffer(&buffer)?;
                }
                Some(sample)
            } else {
                None
            };
            let mut output = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(supplied),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            };
            let mut status = 0;
            let result = unsafe {
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut output), &mut status)
            };
            // Windows bindings use ManuallyDrop; own both returned COM references
            // on success and failure so repeated polling cannot leak them.
            let sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
            drop(unsafe { ManuallyDrop::take(&mut output.pEvents) });
            if let Err(error) = result {
                if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                    return Ok(None);
                }
                if error.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                    // The encoder settled its real output format (it now knows its sequence headers): accept it.
                    unsafe {
                        let format = self.transform.GetOutputAvailableType(0, 0)?;
                        self.transform.SetOutputType(0, &format, 0)?;
                    }
                    return Ok(None);
                }
                return Err(error.into());
            }
            let sample = sample.ok_or("Encoder produced no sample")?;
            let timestamp = unsafe { sample.GetSampleTime()? };
            let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
            let length = unsafe { buffer.GetCurrentLength()? };
            if length == 0 || length > MAX_PACKET {
                return Err("Invalid encoded packet length".into());
            }
            let mut pointer = std::ptr::null_mut();
            unsafe {
                buffer.Lock(&mut pointer, None, None)?;
            }
            let bytes = unsafe { std::slice::from_raw_parts(pointer, length as usize) }.to_vec();
            unsafe {
                buffer.Unlock()?;
            }
            Ok(Some(EncodedFrame { bytes, timestamp }))
        }
    }
}

fn device_manager(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager, Error> {
    unsafe {
        // The encoder works on its own threads.
        let _ = device
            .GetImmediateContext()?
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or("no graphics device manager")?;
        manager.ResetDevice(device, token)?;
        Ok(manager)
    }
}
/// Hands the graphics device to an encoder; false (or an error) when it takes no textures, or not this device's.
fn takes_textures(transform: &IMFTransform, manager: &IMFDXGIDeviceManager) -> Result<bool, Error> {
    unsafe {
        let attributes = transform.GetAttributes()?;
        attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
        if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
            return Ok(false);
        }
        transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
    }
    Ok(true)
}
impl Graphics {
    /// Puts a packed NV12 picture on the card.
    fn upload(&mut self, nv12: &[u8], width: u32, height: u32) -> Result<ID3D11Texture2D, Error> {
        if self.upload.is_none() {
            let make = |usage, bind: i32, cpu: i32| -> Result<ID3D11Texture2D, Error> {
                let mut texture = None;
                unsafe {
                    self.device.CreateTexture2D(
                        &D3D11_TEXTURE2D_DESC {
                            Width: width,
                            Height: height,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_NV12,
                            SampleDesc: DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Usage: usage,
                            BindFlags: bind as u32,
                            CPUAccessFlags: cpu as u32,
                            MiscFlags: 0,
                        },
                        None,
                        Some(&mut texture),
                    )?
                };
                Ok(texture.ok_or("no upload texture")?)
            };
            self.upload = Some((
                make(D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_WRITE.0)?,
                make(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0, 0)?,
            ));
        }
        let (staging, target) = self.upload.as_ref().ok_or("no upload texture")?;
        let (width, rows) = (width as usize, (height + height / 2) as usize);
        if nv12.len() != width * rows {
            return Err("Invalid frame length".into());
        }
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let usable = !mapped.pData.is_null() && pitch >= width;
            if usable {
                // Luma rows, then the interleaved chroma rows with the same pitch.
                for (row, line) in nv12.chunks_exact(width).enumerate() {
                    let to = mapped.pData.cast::<u8>().add(row * pitch);
                    std::ptr::copy_nonoverlapping(line.as_ptr(), to, width);
                }
            }
            self.context.Unmap(staging, 0);
            if !usable {
                return Err("The upload texture could not be written".into());
            }
            self.context.CopyResource(target, staging);
        }
        Ok(target.clone())
    }
}

pub(crate) unsafe fn media_type(
    width: u32,
    height: u32,
    fps: u32,
    subtype: &windows::core::GUID,
) -> windows::core::Result<IMFMediaType> {
    let media = MFCreateMediaType()?;
    media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    media.SetGUID(&MF_MT_SUBTYPE, subtype)?;
    media.SetUINT64(
        &MF_MT_FRAME_SIZE,
        (u64::from(width) << 32) | u64::from(height),
    )?;
    media.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(fps) << 32) | 1)?;
    media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
    media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    Ok(media)
}

fn hardware_count() -> Result<u32, Error> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut pointer = std::ptr::null_mut();
    let mut count = 0;
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&output),
            &mut pointer,
            &mut count,
        )?;
        if count > 0 && pointer.is_null() {
            return Err("Invalid encoder enumeration".into());
        }
        if !pointer.is_null() {
            for activation in std::slice::from_raw_parts_mut(pointer, count as usize) {
                drop(activation.take());
            }
            CoTaskMemFree(Some(pointer.cast()));
        }
    }
    Ok(count)
}

pub fn benchmark() -> Result<(), Error> {
    let mut encoder = Encoder::new(1280, 720, 30, 2_500_000)?;
    println!(
        "Advertised hardware H.264 encoders: {}. Benchmark uses the {} encoder, Baseline, low latency, no B frames.",
        hardware_count()?,
        if encoder.is_hardware() { "HARDWARE" } else { "inbox software" }
    );
    let mut nv12 = vec![128u8; 1280 * 720 * 3 / 2];
    let started = Instant::now();
    let mut encode_time = Duration::ZERO;
    let mut first = None;
    let mut bytes = 0u64;
    let mut outputs = 0u64;
    let mut idr = 0;
    let mut sps = 0;
    let mut pps = 0;
    let mut last_timestamp = None;
    let mut consume = |packets: Vec<EncodedFrame>| -> Result<(), Error> {
        for packet in packets {
            first.get_or_insert_with(|| started.elapsed());
            if last_timestamp.is_some_and(|last| packet.timestamp <= last) {
                return Err("Non-monotonic encoded timestamps".into());
            }
            last_timestamp = Some(packet.timestamp);
            bytes += packet.bytes.len() as u64;
            outputs += 1;
            for (index, prefix) in packet.bytes.windows(3).enumerate() {
                if prefix == [0, 0, 1] && index + 3 < packet.bytes.len() {
                    match packet.bytes[index + 3] & 0x1f {
                        5 => idr += 1,
                        7 => sps += 1,
                        8 => pps += 1,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    };
    for frame in 0..90 {
        for (index, pixel) in nv12[..1280 * 720].iter_mut().enumerate() {
            *pixel = 16 + ((index / 1280 + frame as usize * 4) % 220) as u8;
        }
        let encoding = Instant::now();
        let packets = encoder
            .encode(&nv12, frame)
            .map_err(|error| format!("encode of frame {frame} failed: {error}"))?;
        encode_time += encoding.elapsed();
        consume(packets)?;
        let deadline = started + Duration::from_secs_f64((frame + 1) as f64 / 30.0);
        if let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(remaining);
        }
    }
    consume(
        encoder
            .drain()
            .map_err(|error| format!("drain failed: {error}"))?,
    )?;
    if outputs != 90 || idr == 0 || sps == 0 || pps == 0 {
        return Err(
            "Synthetic H.264 output did not contain all frames and Annex-B SPS/PPS/IDR".into(),
        );
    }
    println!("Synthetic 1280x720 H.264: {outputs} frames, {bytes} bytes, first packet {:.2} ms, mean encode/readback {:.2} ms, IDR {idr}, SPS {sps}, PPS {pps}. Packets stayed in memory; no screen capture, recording or upload.", first.unwrap().as_secs_f64()*1000.0, encode_time.as_secs_f64()*1000.0/90.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyframes(encoder: &mut Encoder, ask_at: u64) -> Vec<u64> {
        let (width, height) = (320usize, 240usize);
        let mut nv12 = vec![128u8; width * height * 3 / 2];
        let mut found = Vec::new();
        for index in 0..90u64 {
            nv12[index as usize * 7] = 20;
            if index == ask_at {
                encoder.force_keyframe();
            }
            for frame in encoder.encode(&nv12, index).unwrap() {
                if frame
                    .bytes
                    .windows(4)
                    .any(|bytes| bytes[..3] == [0, 0, 1] && bytes[3] & 0x1f == 5)
                {
                    found.push(index);
                }
            }
        }
        found
    }

    /// Three seconds of a nearly still picture: a keyframe at the start and when asked, none in between; the ordinary
    /// encoder still sends one a second for viewers that cannot ask.
    #[test]
    fn an_on_request_encoder_sends_keyframes_only_when_asked() {
        let mut encoder = Encoder::software_on_request(320, 240, 30, 500_000).unwrap();
        assert_eq!(keyframes(&mut encoder, 50), [0, 50]);
        drop(encoder);
        let mut encoder = Encoder::software(320, 240, 30, 500_000).unwrap();
        assert_eq!(keyframes(&mut encoder, u64::MAX), [0, 30, 60]);
    }
    /// The relay's share (ADR 0079) can change at any moment: the same encoder follows it, both ways, without a new
    /// keyframe.
    #[test]
    fn a_running_encoder_follows_a_new_bitrate() {
        let (width, height) = (640usize, 360usize);
        let mut encoder = Encoder::software_on_request(640, 360, 30, 4_000_000).unwrap();
        let mut seed = 1u32;
        let mut second = |encoder: &mut Encoder, from: u64| {
            let mut bytes = 0;
            for index in from..from + 60 {
                let mut nv12 = vec![128u8; width * height * 3 / 2];
                for value in &mut nv12[..width * height] {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *value = (seed >> 26) as u8 + 90;
                }
                let frames = encoder.encode(&nv12, index).unwrap();
                // The first half still settles.
                if index >= from + 30 {
                    bytes += frames.iter().map(|frame| frame.bytes.len()).sum::<usize>();
                }
            }
            bytes
        };
        let full = second(&mut encoder, 0);
        assert!(encoder.set_bitrate(1_000_000));
        let less = second(&mut encoder, 60);
        assert!(encoder.set_bitrate(4_000_000));
        let again = second(&mut encoder, 120);
        assert!(less * 2 < full, "{full} then {less}");
        assert!(again > less * 2, "{less} then {again}");
    }
    /// The same on this computer's graphics card, where there is one.
    #[test]
    #[ignore = "needs a graphics-card encoder"]
    fn a_graphics_card_encoder_sends_keyframes_only_when_asked() {
        let mut encoder = Encoder::on_request(320, 240, 30, 500_000).unwrap();
        assert!(encoder.is_hardware());
        assert_eq!(keyframes(&mut encoder, 50), [0, 50]);
        // And when it works on textures of a device, here filled from memory.
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .unwrap()
        };
        let device = device.unwrap();
        let mut encoder = Encoder::on_device(&device, 320, 240, 30, 500_000).unwrap();
        assert_eq!(encoder.device(), Some(&device));
        assert_eq!(keyframes(&mut encoder, 50), [0, 50]);
    }
}
