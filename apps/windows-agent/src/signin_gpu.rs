//! BGRA to NV12 on the graphics card (ADR 0071): the captured texture is copied into a texture this module owns,
//! converted by the D3D11 video processor (BT.601, studio range, as the processor-side conversion in
//! `beacon_remote_session::pixels` does). An encoder on the same card takes the result as it is; for any other, only the
//! NV12 planes are read back. This replaces reading back the whole BGRA frame and converting it on the processor, about
//! 15 ms per frame at the lab laptop's size.
//!
//! Used only where the picture needs nothing else on the way: one upright monitor, encoded at its own size, with the
//! pointer drawn by the viewer. Any failure here makes the caller fall back to the processor path for good.
use crate::HostError;
use std::mem::ManuallyDrop;
use windows::{
    core::Interface,
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
        },
    },
};
use zeroize::Zeroizing;

/// RGB in full range (0-255), the captured desktop.
const RGB_FULL: u32 = 0;
/// YCbCr with the BT.601 matrix (bit 2 clear) in studio range 16-235 (nominal range 1, bits 4-5).
const YCBCR_601_STUDIO: u32 = 1 << 4;

pub(crate) struct Converter {
    context: ID3D11DeviceContext,
    video_context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    /// A copy of the captured frame this module owns (the duplication's own texture may not allow a processor view).
    input: ID3D11Texture2D,
    input_view: ID3D11VideoProcessorInputView,
    /// The converted pictures, used in turn: an encoder reading one on the card may still hold it when the next is made.
    outputs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: std::cell::Cell<usize>,
    staging: ID3D11Texture2D,
    /// The size of the pictures it takes, and of those it makes.
    pub(crate) from: (u32, u32),
    pub(crate) to: (u32, u32),
}

const OUTPUTS: usize = 3;

impl Converter {
    /// A converter on `device` that takes frames of the size `from` and makes them `to` large, or an error when the
    /// graphics card cannot do it.
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        from: (u32, u32),
        to: (u32, u32),
    ) -> Result<Self, HostError> {
        let (width, height) = to;
        if from.0 < 2
            || from.1 < 2
            || width < 2
            || height < 2
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || width > 3840
            || height > 2160
        {
            return Err("No graphics conversion at this size".into());
        }
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: from.0,
            InputHeight: from.1,
            OutputFrameRate: rate,
            OutputWidth: width,
            OutputHeight: height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content)? };
        let input_support =
            unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)? };
        let output_support = unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)? };
        if input_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32 == 0
            || output_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32 == 0
        {
            return Err("The graphics card cannot convert to NV12".into());
        }
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0)? };
        let texture = |(width, height): (u32, u32),
                       format,
                       usage,
                       bind: u32,
                       cpu: u32|
         -> Result<ID3D11Texture2D, HostError> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: bind,
                CPUAccessFlags: cpu,
                MiscFlags: 0,
            };
            let mut made = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut made))? };
            Ok(made.ok_or("Missing graphics texture")?)
        };
        let input = texture(
            from,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            0,
        )?;
        let staging = texture(
            to,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
        )?;
        let mut input_view = None;
        unsafe {
            video_device.CreateVideoProcessorInputView(
                &input,
                &enumerator,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                },
                Some(&mut input_view),
            )?;
        }
        let mut outputs = Vec::with_capacity(OUTPUTS);
        for _ in 0..OUTPUTS {
            let output = texture(
                to,
                DXGI_FORMAT_NV12,
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_RENDER_TARGET.0 as u32,
                0,
            )?;
            let mut view = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &output,
                    &enumerator,
                    &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                        },
                    },
                    Some(&mut view),
                )?
            };
            outputs.push((output, view.ok_or("Missing graphics output view")?));
        }
        unsafe {
            video_context.VideoProcessorSetStreamColorSpace(
                &processor,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: RGB_FULL,
                },
            );
            video_context.VideoProcessorSetOutputColorSpace(
                &processor,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: YCBCR_601_STUDIO,
                },
            );
            video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // No denoising, sharpening or other "improvement" of the picture.
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        }
        Ok(Self {
            context: context.clone(),
            video_context,
            processor,
            input,
            input_view: input_view.ok_or("Missing graphics input view")?,
            outputs,
            next: Default::default(),
            staging,
            from,
            to,
        })
    }

    /// Converts the captured frame into an NV12 texture on the card.
    pub(crate) fn convert(&self, captured: &ID3D11Texture2D) -> Result<ID3D11Texture2D, HostError> {
        let (output, view) = &self.outputs[self.next.get()];
        self.next.set((self.next.get() + 1) % self.outputs.len());
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.input_view.clone())),
            ..Default::default()
        };
        let blt = unsafe {
            self.context.CopyResource(&self.input, captured);
            self.video_context.VideoProcessorBlt(
                &self.processor,
                view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // The stream holds its own reference to the view: release it whatever the result.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        blt?;
        Ok(output.clone())
    }

    /// Reads a converted picture back into memory: its NV12 planes, packed (`width * height * 3 / 2` bytes).
    pub(crate) fn read(
        &self,
        converted: &ID3D11Texture2D,
    ) -> Result<Zeroizing<Vec<u8>>, HostError> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context.CopyResource(&self.staging, converted);
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        let unmap = Unmap {
            context: &self.context,
            texture: &self.staging,
        };
        let (width, height, pitch) = (
            self.to.0 as usize,
            self.to.1 as usize,
            mapped.RowPitch as usize,
        );
        if mapped.pData.is_null() || pitch < width {
            return Err("Missing converted frame".into());
        }
        // NV12 in a mapped texture: the luma rows, then the interleaved chroma rows with the same pitch.
        let source = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * (height + height / 2))
        };
        let mut out = Zeroizing::new(vec![0u8; width * height * 3 / 2]);
        for row in 0..height + height / 2 {
            out[row * width..(row + 1) * width]
                .copy_from_slice(&source[row * pitch..row * pitch + width]);
        }
        drop(unmap);
        Ok(out)
    }
}

struct Unmap<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
}
impl Drop for Unmap<'_> {
    fn drop(&mut self) {
        unsafe { self.context.Unmap(self.texture, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beacon_remote_session::{camera_decode::Decoder, encoder::Encoder, pixels};

    /// Made-up pictures through this computer's graphics card, converted and encoded without leaving it, and decoded
    /// again: each picture is the one just converted (not the one before), in the right place and colours.
    #[test]
    #[ignore = "needs a graphics-card encoder"]
    fn a_picture_that_stays_on_the_card_is_encoded_as_it_is() {
        const W: u32 = 1280;
        const H: u32 = 720;
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .unwrap()
        };
        let (device, context) = (device.unwrap(), context.unwrap());
        // Two halves of different colours, each darker towards the bottom; odd pictures have them swapped.
        let picture = |odd: bool| {
            let mut bgra = vec![255u8; (W * H * 4) as usize];
            for (at, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (at as u32 % W, at as u32 / W);
                let level = (230 - y * 150 / H) as u8;
                let colour = if (x < W / 2) != odd {
                    [40, 60, level]
                } else {
                    [level, 200, 30]
                };
                pixel[..3].copy_from_slice(&colour);
            }
            bgra
        };
        let converter = Converter::new(&device, &context, (W, H), (W, H)).unwrap();
        const SMALL: (u32, u32) = (960, 540);
        let shrinking = Converter::new(&device, &context, (W, H), SMALL).unwrap();
        let mut encoder = Encoder::on_device(&device, W, H, 60, 12_000_000).unwrap();
        let mut decoder = Decoder::new(W as u16, H as u16).unwrap();
        let worst = |picture: &[u8], wanted: &[u8]| {
            // The edge between the halves blurs in the shared colour samples and the encoding: leave it out.
            picture
                .iter()
                .zip(wanted)
                .enumerate()
                .filter(|(at, _)| (*at as u32 % W).abs_diff(W / 2) > 16)
                .map(|(_, (a, b))| a.abs_diff(*b))
                .max()
                .unwrap()
        };
        for index in 0..12u64 {
            let bgra = picture(index % 2 == 1);
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: bgra.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            };
            let mut screen = None;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            unsafe {
                device
                    .CreateTexture2D(&desc, Some(&data), Some(&mut screen))
                    .unwrap()
            };
            let screen = screen.unwrap();
            // Smaller: the same picture, for a viewer with less room (ADR 0125).
            let small = shrinking
                .read(&shrinking.convert(&screen).unwrap())
                .unwrap();
            let mut wanted = vec![0u8; (SMALL.0 * SMALL.1 * 3 / 2) as usize];
            pixels::nv12(&bgra, W, H, &mut wanted, SMALL.0, SMALL.1).unwrap();
            let differs = small
                .iter()
                .zip(&wanted)
                .enumerate()
                .filter(|(at, _)| (*at as u32 % SMALL.0).abs_diff(SMALL.0 / 2) > 16)
                .map(|(_, (a, b))| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(differs <= 4, "made smaller, it differs by {differs}");
            let converted = converter.convert(&screen).unwrap();
            let mut wanted = vec![0u8; (W * H * 3 / 2) as usize];
            pixels::nv12(&bgra, W, H, &mut wanted, W, H).unwrap();
            let read = worst(&converter.read(&converted).unwrap(), &wanted);
            assert!(read <= 4, "converted differs by {read}");
            let packets = encoder.encode_texture(&converted, index).unwrap();
            assert_eq!(packets.len(), 1, "the frame leaves with its own turn");
            let decoded = decoder
                .decode(&packets[0].bytes, index as u32 * 16)
                .unwrap();
            if let Some(shown) = decoded.last() {
                let shown = worst(shown, &wanted);
                assert!(shown < 32, "picture {index} differs by {shown}");
            } else {
                assert!(index < 2, "no picture {index}");
            }
        }
    }
}
