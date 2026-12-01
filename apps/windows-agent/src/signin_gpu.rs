//! BGRA to NV12 on the graphics card (ADR 0071): the captured texture is copied into a texture this module owns,
//! converted by the D3D11 video processor (BT.601, studio range, as the processor-side conversion in
//! `beacon_remote_session::pixels` does) and only the NV12 planes are read back. This replaces reading back the whole
//! BGRA frame and converting it on the processor, about 15 ms per frame at the lab laptop's size.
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
    output_view: ID3D11VideoProcessorOutputView,
    output: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl Converter {
    /// A converter for `width` x `height` frames on `device`, or an error when the graphics card cannot do it.
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<Self, HostError> {
        if width < 2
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
            InputWidth: width,
            InputHeight: height,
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
        let texture = |format, usage, bind: u32, cpu: u32| -> Result<ID3D11Texture2D, HostError> {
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
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            0,
        )?;
        let output = texture(
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
        )?;
        let staging = texture(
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
        let mut output_view = None;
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
                Some(&mut output_view),
            )?;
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
            output_view: output_view.ok_or("Missing graphics output view")?,
            output,
            staging,
            width,
            height,
        })
    }

    /// Converts the captured frame and reads back its NV12 planes, packed (`width * height * 3 / 2` bytes).
    pub(crate) fn convert(
        &self,
        captured: &ID3D11Texture2D,
    ) -> Result<Zeroizing<Vec<u8>>, HostError> {
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.input_view.clone())),
            ..Default::default()
        };
        let blt = unsafe {
            self.context.CopyResource(&self.input, captured);
            self.video_context.VideoProcessorBlt(
                &self.processor,
                &self.output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // The stream holds its own reference to the view: release it whatever the result.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        blt?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context.CopyResource(&self.staging, &self.output);
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        let unmap = Unmap {
            context: &self.context,
            texture: &self.staging,
        };
        let (width, height, pitch) = (
            self.width as usize,
            self.height as usize,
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
