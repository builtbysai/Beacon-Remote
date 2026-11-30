//! Memory-only normalization for DXGI's unrotated BGRA surface and separate
//! pointer. No graphics, input, logging or file operations occur in this module.
use crate::HostError;
use zeroize::Zeroizing;

pub(crate) const MAX_FRAME: usize = 256 * 1024 * 1024;
pub(crate) const MAX_CURSOR: usize = 4 * 1024 * 1024;
#[derive(Clone, Copy)]
pub(crate) enum Rotation {
    Identity,
    Clockwise90,
    Clockwise180,
    Clockwise270,
}
impl Rotation {
    pub(crate) fn from_code(code: i32) -> Result<Self, HostError> {
        match code {
            0 | 1 => Ok(Self::Identity),
            2 => Ok(Self::Clockwise90),
            3 => Ok(Self::Clockwise180),
            4 => Ok(Self::Clockwise270),
            _ => Err("Invalid sign-in display rotation".into()),
        }
    }
    pub(crate) fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Clockwise90 | Self::Clockwise270 => (height, width),
            _ => (width, height),
        }
    }
}
pub(crate) fn dimensions(width: u32, height: u32, pitch: u32) -> Result<(usize, usize), HostError> {
    let row = (width as usize)
        .checked_mul(4)
        .ok_or("Invalid sign-in frame dimensions")?;
    let length = (pitch as usize)
        .checked_mul(height as usize)
        .ok_or("Invalid sign-in frame dimensions")?;
    if width == 0
        || height == 0
        || row > pitch as usize
        || length > MAX_FRAME
        || length > isize::MAX as usize
    {
        return Err("Invalid sign-in frame dimensions".into());
    }
    Ok((row, length))
}
pub(crate) fn normalize(
    source: &[u8],
    width: u32,
    height: u32,
    pitch: u32,
    rotation: Rotation,
) -> Result<Zeroizing<Vec<u8>>, HostError> {
    let (row, length) = dimensions(width, height, pitch)?;
    if source.len() < length {
        return Err("Truncated sign-in frame".into());
    }
    let mut pixels = Zeroizing::new(vec![0u8; row * height as usize]);
    if matches!(rotation, Rotation::Identity) {
        for (y, output) in pixels.chunks_exact_mut(row).enumerate() {
            output.copy_from_slice(&source[y * pitch as usize..y * pitch as usize + row]);
        }
    } else {
        let (out_width, _) = rotation.size(width, height);
        for (index, output) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (index % out_width as usize, index / out_width as usize);
            let (sx, sy) = match rotation {
                Rotation::Clockwise90 => (y, height as usize - 1 - x),
                Rotation::Clockwise180 => (width as usize - 1 - x, height as usize - 1 - y),
                Rotation::Clockwise270 => (width as usize - 1 - y, x),
                Rotation::Identity => unreachable!(),
            };
            let offset = sy * pitch as usize + sx * 4;
            output.copy_from_slice(&source[offset..offset + 4]);
        }
    }
    Ok(pixels)
}

/// All monitors at once (ADR 0068): draws one monitor's upright BGRA picture (`source`, `width` x `height`) into the
/// rectangle at (`left`, `top`) of size `target_width` x `target_height` on a canvas `canvas_width` pixels wide. Each
/// canvas pixel is the average of the source pixels it covers (text stays legible when shrunk); parts outside the
/// canvas are left out.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_scaled(
    source: &[u8],
    width: u32,
    height: u32,
    canvas: &mut [u8],
    canvas_width: u32,
    left: u32,
    top: u32,
    target_width: u32,
    target_height: u32,
) -> Result<(), HostError> {
    let (_, length) = dimensions(width, height, width.checked_mul(4).ok_or("Invalid width")?)?;
    if source.len() != length
        || canvas_width == 0
        || !canvas.len().is_multiple_of(canvas_width as usize * 4)
    {
        return Err("Invalid monitor picture".into());
    }
    if target_width == 0 || target_height == 0 {
        return Ok(());
    }
    let canvas_height = (canvas.len() / (canvas_width as usize * 4)) as u32;
    let (sw, sh) = (width as u64, height as u64);
    let (tw, th) = (target_width as u64, target_height as u64);
    for ty in 0..target_height.min(canvas_height.saturating_sub(top)) {
        // The source rows this canvas row covers: [y0, y1), at least one.
        let y0 = (ty as u64 * sh / th) as usize;
        let y1 = (((ty as u64 + 1) * sh).div_ceil(th) as usize).clamp(y0 + 1, height as usize);
        let row = (top + ty) as usize * canvas_width as usize * 4;
        for tx in 0..target_width.min(canvas_width.saturating_sub(left)) {
            let x0 = (tx as u64 * sw / tw) as usize;
            let x1 = (((tx as u64 + 1) * sw).div_ceil(tw) as usize).clamp(x0 + 1, width as usize);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                let line = sy * width as usize * 4;
                for sx in x0..x1 {
                    let pixel = &source[line + sx * 4..line + sx * 4 + 4];
                    for channel in 0..4 {
                        sum[channel] += u32::from(pixel[channel]);
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u32;
            let at = row + (left + tx) as usize * 4;
            for channel in 0..4 {
                canvas[at + channel] = (sum[channel] / count) as u8;
            }
        }
    }
    Ok(())
}

struct Shape {
    kind: u32,
    width: usize,
    height: usize,
    pitch: usize,
    hot_x: u32,
    hot_y: u32,
    bytes: Zeroizing<Vec<u8>>,
}
/// The largest pointer the viewer draws itself (larger ones, such as accessibility sizes, stay in the picture).
pub(crate) const LOCAL_CURSOR_MAX: usize = 128;
/// The pointer as a PNG (RGBA, 8 bits): the sign-in connection carries messages of at most 4096 bytes, and a pointer
/// is mostly transparent, so it compresses to a few hundred bytes where raw RGBA would not fit.
pub(crate) fn png(image: &CursorImage) -> Vec<u8> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&image.width.to_be_bytes());
    header.extend_from_slice(&image.height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, no interlace
                                                // Each row starts with filter 0 (none).
    let row = (image.width * 4) as usize;
    let mut raw = Vec::with_capacity((row + 1) * image.height as usize);
    for line in image.rgba.chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = zlib.write_all(&raw);
    let data = zlib.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}
/// Half the size (for a pointer PNG too large for one message), each pixel the alpha-weighted average of a 2x2 block (odd edges keep their last row or column).
pub(crate) fn halve(image: &CursorImage) -> CursorImage {
    let (width, height) = (image.width.div_ceil(2), image.height.div_ceil(2));
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                if sx >= image.width || sy >= image.height {
                    continue;
                }
                let at = ((sy * image.width + sx) * 4) as usize;
                let alpha = u32::from(image.rgba[at + 3]);
                for (total, value) in sum.iter_mut().zip(&image.rgba[at..at + 3]) {
                    *total += u32::from(*value) * alpha;
                }
                sum[3] += alpha;
                count += 1;
            }
            let out = ((y * width + x) * 4) as usize;
            if let (Some(alpha_total), true) = (std::num::NonZeroU32::new(sum[3]), count > 0) {
                for (target, total) in rgba[out..out + 3].iter_mut().zip(&sum[..3]) {
                    *target = (*total / alpha_total) as u8;
                }
                rgba[out + 3] = (sum[3] / count) as u8;
            }
        }
    }
    CursorImage {
        width,
        height,
        hot_x: (image.hot_x / 2).min(width - 1),
        hot_y: (image.hot_y / 2).min(height - 1),
        rgba,
    }
}
/// A pointer image for the viewer to draw at its own mouse position: straight RGBA, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub rgba: Vec<u8>,
}
#[derive(Default)]
pub(crate) struct Cursor {
    visible: bool,
    x: i32,
    y: i32,
    shape: Option<Shape>,
    /// Counts shape changes, so a change can be sent once.
    generation: u64,
}
impl Cursor {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }
    /// The current shape as RGBA for the viewer, or None when there is none or it is too large to send. Inverting
    /// pixels (a text cursor) cannot be drawn by a browser, so they become black, which shows on most backgrounds.
    pub(crate) fn image(&self) -> Option<CursorImage> {
        let shape = self.shape.as_ref()?;
        if shape.width > LOCAL_CURSOR_MAX || shape.height > LOCAL_CURSOR_MAX {
            return None;
        }
        let mut rgba = vec![0u8; shape.width * shape.height * 4];
        for y in 0..shape.height {
            for x in 0..shape.width {
                let out = &mut rgba[(y * shape.width + x) * 4..(y * shape.width + x) * 4 + 4];
                match shape.kind {
                    1 => {
                        let bit = 0x80 >> (x % 8);
                        let and = shape.bytes[y * shape.pitch + x / 8] & bit != 0;
                        let xor = shape.bytes[(y + shape.height) * shape.pitch + x / 8] & bit != 0;
                        let value = match (and, xor) {
                            (true, false) => None,        // transparent
                            (false, false) => Some(0u8),  // black
                            (false, true) => Some(255u8), // white
                            (true, true) => Some(0u8),    // inverted: black
                        };
                        if let Some(value) = value {
                            out.copy_from_slice(&[value, value, value, 255]);
                        }
                    }
                    2 | 4 => {
                        let input =
                            &shape.bytes[y * shape.pitch + x * 4..y * shape.pitch + x * 4 + 4];
                        let (b, g, r, a) = (input[0], input[1], input[2], input[3]);
                        if shape.kind == 2 {
                            out.copy_from_slice(&[r, g, b, a]);
                        } else if a == 0 {
                            // Masked colour: alpha 0 replaces the screen with this colour.
                            out.copy_from_slice(&[r, g, b, 255]);
                        } else if (r, g, b) != (0, 0, 0) {
                            // XOR with the screen; a browser cannot, so draw it black.
                            out.copy_from_slice(&[0, 0, 0, 255]);
                        }
                    }
                    _ => return None,
                }
            }
        }
        let image = CursorImage {
            width: shape.width as u32,
            height: shape.height as u32,
            hot_x: shape.hot_x.min(shape.width as u32 - 1),
            hot_y: shape.hot_y.min(shape.height as u32 - 1),
            rgba,
        };
        Some(image)
    }
    pub(crate) fn position(&mut self, timestamp: i64, x: i32, y: i32, visible: bool) {
        // Desktop-only updates do not reset the last hardware pointer state.
        if timestamp != 0 {
            self.x = x;
            self.y = y;
            self.visible = visible;
        }
    }
    pub(crate) fn state(&self) -> (bool, i32, i32) {
        (self.visible, self.x, self.y)
    }
    pub(crate) fn needs_shape(&self) -> bool {
        self.visible && self.shape.is_none()
    }
    pub(crate) fn shape(
        &mut self,
        kind: u32,
        width: u32,
        height: u32,
        pitch: u32,
        hot: (u32, u32),
        bytes: Zeroizing<Vec<u8>>,
    ) -> Result<(), HostError> {
        let (width, full_height, pitch) = (width as usize, height as usize, pitch as usize);
        let required = pitch
            .checked_mul(full_height)
            .ok_or("Invalid sign-in pointer dimensions")?;
        let row = match kind {
            1 if full_height.is_multiple_of(2) => width.div_ceil(8),
            2 | 4 => width
                .checked_mul(4)
                .ok_or("Invalid sign-in pointer width")?,
            _ => return Err("Invalid sign-in pointer type or mask height".into()),
        };
        if width == 0
            || full_height == 0
            || width > 4096
            || full_height > 8192
            || row > pitch
            || required > MAX_CURSOR
            || bytes.len() < required
            || bytes.len() > MAX_CURSOR
        {
            return Err("Invalid sign-in pointer dimensions".into());
        }
        if kind == 4 {
            for y in 0..full_height {
                for x in 0..width {
                    if !matches!(bytes[y * pitch + x * 4 + 3], 0 | 255) {
                        return Err("Invalid sign-in pointer alpha mask".into());
                    }
                }
            }
        }
        self.shape = Some(Shape {
            kind,
            width,
            height: if kind == 1 {
                full_height / 2
            } else {
                full_height
            },
            pitch,
            hot_x: hot.0,
            hot_y: hot.1,
            bytes,
        });
        self.generation += 1;
        Ok(())
    }
    pub(crate) fn compose(
        &self,
        pixels: &mut [u8],
        width: u32,
        height: u32,
    ) -> Result<(), HostError> {
        let pitch = width.checked_mul(4).ok_or("Invalid sign-in frame width")?;
        let (_, length) = dimensions(width, height, pitch)?;
        if pixels.len() != length {
            return Err("Invalid sign-in frame length".into());
        }
        if !self.visible {
            return Ok(());
        } // driver already drew it, or hidden
        let shape = self.shape.as_ref().ok_or("Missing sign-in pointer shape")?;
        // Pointer Position is the top-left, already in desktop coordinates.
        // DXGI HotSpot is deliberately not subtracted or rotated here.
        let left = (self.x as i64).clamp(0, width as i64);
        let top = (self.y as i64).clamp(0, height as i64);
        let right = (self.x as i64 + shape.width as i64).clamp(0, width as i64);
        let bottom = (self.y as i64 + shape.height as i64).clamp(0, height as i64);
        for y in top..bottom {
            for x in left..right {
                let sx = (x - self.x as i64) as usize;
                let sy = (y - self.y as i64) as usize;
                let offset = y as usize * pitch as usize + x as usize * 4;
                let pixel = &mut pixels[offset..offset + 4];
                match shape.kind {
                    1 => {
                        let bit = 0x80 >> (sx % 8);
                        let and = if shape.bytes[sy * shape.pitch + sx / 8] & bit != 0 {
                            255
                        } else {
                            0
                        };
                        let xor =
                            if shape.bytes[(sy + shape.height) * shape.pitch + sx / 8] & bit != 0 {
                                255
                            } else {
                                0
                            };
                        for channel in &mut pixel[..3] {
                            *channel = (*channel & and) ^ xor;
                        }
                    }
                    2 | 4 => {
                        let input =
                            &shape.bytes[sy * shape.pitch + sx * 4..sy * shape.pitch + sx * 4 + 4];
                        for c in 0..3 {
                            pixel[c] = if shape.kind == 4 {
                                if input[3] == 255 {
                                    pixel[c] ^ input[c]
                                } else {
                                    input[c]
                                }
                            } else {
                                ((input[c] as u32 * input[3] as u32
                                    + pixel[c] as u32 * (255 - input[3] as u32)
                                    + 127)
                                    / 255) as u8
                            };
                        }
                    }
                    _ => return Err("Invalid cached sign-in pointer".into()),
                }
                pixel[3] = 255;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_monitor_lands_in_its_place_on_the_canvas_averaged_when_shrunk() {
        // A 4x2 picture: left half white, right half black.
        let mut source = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..2 {
                source[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].copy_from_slice(&[255; 4]);
            }
        }
        // Shrunk to 2x1 at (1, 1) on a 4x3 canvas: one white and one black pixel, nothing else touched.
        let mut canvas = vec![7u8; 4 * 3 * 4];
        place_scaled(&source, 4, 2, &mut canvas, 4, 1, 1, 2, 1).unwrap();
        let at = |x: usize, y: usize| canvas[(y * 4 + x) * 4];
        assert_eq!((at(1, 1), at(2, 1)), (255, 0));
        assert_eq!((at(0, 1), at(3, 1), at(1, 0), at(1, 2)), (7, 7, 7, 7));
        // Two source pixels into one: their average.
        let mut half = vec![0u8; 4];
        place_scaled(&source[..7 * 4], 4, 2, &mut half, 1, 0, 0, 1, 1)
            .expect_err("a source of the wrong length is refused");
        let mut one = vec![0u8; 4];
        place_scaled(&source, 4, 2, &mut one, 1, 0, 0, 1, 1).unwrap();
        assert_eq!(one[0], 127);
        // Running off the canvas edge is clipped, never a panic.
        let mut small = vec![0u8; 2 * 2 * 4];
        place_scaled(&source, 4, 2, &mut small, 2, 1, 1, 4, 2).unwrap();
        assert_eq!(small[(2 + 1) * 4], 255);
    }
    #[test]
    fn the_viewer_gets_the_pointer_as_rgba_with_its_hotspot() {
        let mut cursor = Cursor::default();
        assert!(cursor.image().is_none());
        // Monochrome 2x1 (AND row, then XOR row): transparent, then white.
        cursor
            .shape(
                1,
                2,
                2,
                1,
                (1, 0),
                Zeroizing::new(vec![0b1000_0000, 0b0100_0000]),
            )
            .unwrap();
        let image = cursor.image().unwrap();
        assert_eq!(
            (image.width, image.height, image.hot_x, image.hot_y),
            (2, 1, 1, 0)
        );
        assert_eq!(image.rgba, [0, 0, 0, 0, 255, 255, 255, 255]);
        let first = cursor.generation();
        // Colour BGRA becomes RGBA, alpha kept; a new shape is a new generation.
        cursor
            .shape(2, 1, 1, 4, (5, 5), Zeroizing::new(vec![10, 20, 30, 128]))
            .unwrap();
        assert!(cursor.generation() > first);
        let image = cursor.image().unwrap();
        assert_eq!(image.rgba, [30, 20, 10, 128]);
        // The hotspot stays inside the image.
        assert_eq!((image.hot_x, image.hot_y), (0, 0));
        // Masked colour: alpha 0 draws the colour, an XOR pixel becomes black, XOR with black is transparent.
        cursor
            .shape(
                4,
                3,
                1,
                12,
                (0, 0),
                Zeroizing::new(vec![1, 2, 3, 0, 9, 9, 9, 255, 0, 0, 0, 255]),
            )
            .unwrap();
        assert_eq!(
            cursor.image().unwrap().rgba,
            [3, 2, 1, 255, 0, 0, 0, 255, 0, 0, 0, 0]
        );
        // A high-DPI pointer keeps its real size; halving (for a PNG too large for one message) moves the hotspot too.
        cursor
            .shape(
                2,
                100,
                2,
                400,
                (99, 1),
                Zeroizing::new([255u8, 255, 255, 255].repeat(200)),
            )
            .unwrap();
        let image = cursor.image().unwrap();
        assert_eq!(
            (image.width, image.height, image.hot_x, image.hot_y),
            (100, 2, 99, 1)
        );
        let half = halve(&image);
        assert_eq!(
            (half.width, half.height, half.hot_x, half.hot_y),
            (50, 1, 49, 0)
        );
        assert_eq!(&half.rgba[..4], &[255, 255, 255, 255]);
        // Too large for the viewer: it stays in the picture.
        cursor
            .shape(2, 129, 1, 516, (0, 0), Zeroizing::new(vec![0; 516]))
            .unwrap();
        assert!(cursor.image().is_none());
    }
    #[test]
    fn the_pointer_png_is_a_valid_rgba_image_that_inflates_back_to_its_pixels() {
        use std::io::Read;
        let image = CursorImage {
            width: 2,
            height: 2,
            hot_x: 0,
            hot_y: 0,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 128],
        };
        let png = png(&image);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..29], &[0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0]);
        let idat_length = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&png[41..41 + idat_length])
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(
            raw,
            [0, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 128]
        );
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        // A typical 32x32 pointer, mostly transparent, is far below the message limit.
        let mut arrow = vec![0u8; 32 * 32 * 4];
        for y in 0..20 {
            for x in 0..=y / 2 {
                arrow[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4]
                    .copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let small = super::png(&CursorImage {
            width: 32,
            height: 32,
            hot_x: 0,
            hot_y: 0,
            rgba: arrow,
        });
        assert!(small.len() < 600, "{}", small.len());
    }
    #[test]
    fn gpu_readback_rejects_unbounded_and_truncated_rows() {
        assert_eq!(dimensions(2, 3, 16).unwrap(), (8, 48));
        for (width, height, pitch) in [
            (0, 3, 16),
            (2, 0, 16),
            (3, 2, 8),
            (8192, 8193, 32768),
            (u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert!(dimensions(width, height, pitch).is_err());
        }
        assert!(normalize(&[0; 20], 2, 2, 12, Rotation::Identity).is_err());
    }
    #[test]
    fn non_square_padded_surface_rotates_in_all_four_orientations() {
        let mut source = Vec::new();
        for row in [[1, 2], [3, 4], [5, 6]] {
            for value in row {
                source.extend_from_slice(&[value, value + 10, value + 20, 255]);
            }
            source.extend_from_slice(&[99; 4]);
        }
        for (code, expected, size) in [
            (1, vec![1, 2, 3, 4, 5, 6], (2, 3)),
            (2, vec![5, 3, 1, 6, 4, 2], (3, 2)),
            (3, vec![6, 5, 4, 3, 2, 1], (2, 3)),
            (4, vec![2, 4, 6, 1, 3, 5], (3, 2)),
        ] {
            let rotation = Rotation::from_code(code).unwrap();
            assert_eq!(rotation.size(2, 3), size);
            let pixels = normalize(&source, 2, 3, 12, rotation).unwrap();
            assert_eq!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[0])
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[1] == pixel[0] + 10
                    && pixel[2] == pixel[0] + 20
                    && pixel[3] == 255));
        }
        assert!(Rotation::from_code(5).is_err());
    }
    #[test]
    fn mono_masks_cover_black_white_unchanged_and_inverted_pixels_with_clipping() {
        let mut cursor = Cursor::default();
        cursor
            .shape(1, 4, 2, 2, (0, 0), Zeroizing::new(vec![0x30, 99, 0x50, 99]))
            .unwrap();
        cursor.position(1, 0, 0, true);
        let mut pixels = [0x12, 0x34, 0x56, 255].repeat(4);
        cursor.compose(&mut pixels, 4, 1).unwrap();
        assert_eq!(
            pixels,
            [0, 0, 0, 255, 255, 255, 255, 255, 0x12, 0x34, 0x56, 255, 0xed, 0xcb, 0xa9, 255]
        );
        cursor.position(2, -1, 0, true);
        let mut clipped = [0x12, 0x34, 0x56, 255].repeat(2);
        cursor.compose(&mut clipped, 2, 1).unwrap();
        assert_eq!(clipped, [255, 255, 255, 255, 0x12, 0x34, 0x56, 255]);
        cursor.position(0, 0, 0, false);
        assert_eq!(cursor.state(), (true, -1, 0));
        cursor.position(3, i32::MIN, i32::MAX, true);
        let previous = clipped.clone();
        cursor.compose(&mut clipped, 2, 1).unwrap();
        assert_eq!(clipped, previous);
    }
    #[test]
    fn color_and_masked_color_follow_alpha_rules_without_padding_or_double_pointer() {
        let mut cursor = Cursor::default();
        cursor
            .shape(
                2,
                3,
                1,
                16,
                (0, 0),
                Zeroizing::new(vec![
                    200, 100, 0, 0, 200, 100, 0, 128, 200, 100, 0, 255, 99, 99, 99, 99,
                ]),
            )
            .unwrap();
        cursor.position(1, 0, 0, true);
        let mut pixels = [20, 40, 60, 255].repeat(3);
        cursor.compose(&mut pixels, 3, 1).unwrap();
        assert_eq!(
            pixels,
            [20, 40, 60, 255, 110, 70, 30, 255, 200, 100, 0, 255]
        );
        cursor
            .shape(
                4,
                2,
                1,
                8,
                (0, 0),
                Zeroizing::new(vec![1, 2, 3, 0, 1, 2, 3, 255]),
            )
            .unwrap();
        let mut masked = [20, 40, 60, 255].repeat(2);
        cursor.compose(&mut masked, 2, 1).unwrap();
        assert_eq!(masked, [1, 2, 3, 255, 21, 42, 63, 255]);
        cursor.position(2, 0, 0, false);
        let previous = masked.clone();
        cursor.compose(&mut masked, 2, 1).unwrap();
        assert_eq!(masked, previous);
        assert!(cursor
            .shape(4, 1, 1, 4, (0, 0), Zeroizing::new(vec![1, 2, 3, 128]))
            .is_err());
        assert!(cursor
            .shape(1, 1, 3, 1, (0, 0), Zeroizing::new(vec![0; 3]))
            .is_err());
        assert!(cursor
            .shape(2, 2, 1, 4, (0, 0), Zeroizing::new(vec![0; 4]))
            .is_err());
        assert!(cursor
            .shape(2, 4096, 4096, 16384, (0, 0), Zeroizing::new(vec![]))
            .is_err());
    }
}
