//! Bounded BT.601 limited-range BGRA → NV12 conversion with aspect-preserving fit.
//!
//! On the latency path (ADR 0071): every captured frame passes through here before the encoder, so the scaling
//! positions are computed once per frame (not per pixel) and the rows are split across a few threads.

/// Pictures smaller than this convert on the calling thread (threads cost more than they save).
const PARALLEL_FROM: u64 = 640 * 360;
/// Keeps the conversion from taking over a small computer's processor.
const MAX_THREADS: usize = 4;

/// The whole output is the one picture, fitted and centered; the rest is black.
pub fn nv12(
    bgra: &[u8],
    sw: u32,
    sh: u32,
    output: &mut [u8],
    w: u32,
    h: u32,
) -> Result<(), &'static str> {
    if sw == 0 || sh == 0 || w < 2 || h < 2 {
        return Err("Invalid bounded pixel frame");
    }
    let (fw, fh) = if u64::from(sw) * u64::from(h) > u64::from(sh) * u64::from(w) {
        (
            w,
            ((u64::from(sh) * u64::from(w) / u64::from(sw)) as u32).max(2) & !1,
        )
    } else {
        (
            ((u64::from(sw) * u64::from(h) / u64::from(sh)) as u32).max(2) & !1,
            h,
        )
    };
    let place = (((w - fw) / 2) & !1, ((h - fh) / 2) & !1, fw, fh);
    blank(output);
    nv12_at(bgra, sw, sh, output, (w, h), place)
}

/// Makes an NV12 picture black.
pub fn blank(output: &mut [u8]) {
    let luma = output.len() / 3 * 2;
    output[..luma].fill(16);
    output[luma..].fill(128);
}

/// Draws one picture into the rectangle `place` (x, y, width, height; all even) of an NV12 picture of `size`, leaving
/// the rest as it is. Several displays share one picture this way without first being copied together.
pub fn nv12_at(
    bgra: &[u8],
    sw: u32,
    sh: u32,
    output: &mut [u8],
    (w, h): (u32, u32),
    (ox, oy, fw, fh): (u32, u32, u32, u32),
) -> Result<(), &'static str> {
    let source_size = u64::from(sw)
        .checked_mul(u64::from(sh))
        .and_then(|size| size.checked_mul(4))
        .ok_or("Source dimensions overflow")?;
    let target_size = u64::from(w) * u64::from(h) * 3 / 2;
    if sw == 0
        || sh == 0
        || source_size > 64 * 1024 * 1024
        || source_size != bgra.len() as u64
        || w < 2
        || h < 2
        || w > 3840
        || h > 2160
        || !w.is_multiple_of(2)
        || !h.is_multiple_of(2)
        || target_size != output.len() as u64
        || [ox, oy, fw, fh]
            .iter()
            .any(|value| !value.is_multiple_of(2))
        || fw == 0
        || fh == 0
        || ox.checked_add(fw).is_none_or(|right| right > w)
        || oy.checked_add(fh).is_none_or(|bottom| bottom > h)
    {
        return Err("Invalid bounded pixel frame");
    }
    let y_size = (w * h) as usize;
    let (luma, chroma) = output.split_at_mut(y_size);
    // Where each output column and row reads from (nearest source pixel), as byte offsets into the source.
    let columns: Vec<usize> = (0..fw)
        .map(|x| (u64::from(x) * u64::from(sw) / u64::from(fw)) as usize * 4)
        .collect();
    let rows: Vec<usize> = (0..fh)
        .map(|y| (u64::from(y) * u64::from(sh) / u64::from(fh)) as usize * sw as usize * 4)
        .collect();
    let picture = Picture {
        bgra,
        columns: &columns,
        rows: &rows,
        w: w as usize,
        ox: ox as usize,
    };
    // Row pairs (one chroma row each) of the fitted picture, split into bands that touch disjoint output rows.
    let pairs = (fh / 2) as usize;
    let threads = if u64::from(fw) * u64::from(fh) >= PARALLEL_FROM {
        std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, MAX_THREADS)
            .min(pairs.max(1))
    } else {
        1
    };
    let w = w as usize;
    let oy = oy as usize;
    let mut luma = &mut luma[oy * w..(oy + 2 * pairs) * w];
    let mut chroma = &mut chroma[(oy / 2) * w..(oy / 2 + pairs) * w];
    if threads == 1 {
        picture.band(0, pairs, luma, chroma);
        return Ok(());
    }
    let per = pairs.div_ceil(threads);
    std::thread::scope(|scope| {
        let mut first = 0;
        while first < pairs {
            let count = per.min(pairs - first);
            let (band_luma, rest_luma) = std::mem::take(&mut luma).split_at_mut(count * 2 * w);
            let (band_chroma, rest_chroma) = std::mem::take(&mut chroma).split_at_mut(count * w);
            luma = rest_luma;
            chroma = rest_chroma;
            let picture = &picture;
            let start = first;
            scope.spawn(move || picture.band(start, count, band_luma, band_chroma));
            first += count;
        }
    });
    Ok(())
}

struct Picture<'a> {
    bgra: &'a [u8],
    columns: &'a [usize],
    rows: &'a [usize],
    /// The output width, and the left edge of the fitted picture in it.
    w: usize,
    ox: usize,
}

impl Picture<'_> {
    /// Converts `count` row pairs starting at pair `first` into `luma` (2 rows each) and `chroma` (1 row each).
    fn band(&self, first: usize, count: usize, luma: &mut [u8], chroma: &mut [u8]) {
        let w = self.w;
        for pair in 0..count {
            let y = (first + pair) * 2;
            let top = self.rows[y];
            let bottom = self.rows[y + 1];
            let (upper, lower) = luma[pair * 2 * w..(pair * 2 + 2) * w].split_at_mut(w);
            let uv = &mut chroma[pair * w..(pair + 1) * w];
            for x in (0..self.columns.len()).step_by(2) {
                let mut sum = [0i32; 3];
                for (row, out) in [(top, &mut *upper), (bottom, &mut *lower)] {
                    for dx in 0..2 {
                        let offset = row + self.columns[x + dx];
                        let r = i32::from(self.bgra[offset + 2]);
                        let g = i32::from(self.bgra[offset + 1]);
                        let b = i32::from(self.bgra[offset]);
                        out[self.ox + x + dx] =
                            (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
                        sum[0] += r;
                        sum[1] += g;
                        sum[2] += b;
                    }
                }
                let [r, g, b] = sum.map(|v| v / 4);
                uv[self.ox + x] =
                    (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                uv[self.ox + x + 1] =
                    (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_displays_share_one_picture_each_in_its_own_place() {
        // White on the left, red on the right and lower; the corner no display covers stays black.
        let mut output = vec![0; 8 * 4 * 3 / 2];
        blank(&mut output);
        nv12_at(&[255; 16], 2, 2, &mut output, (8, 4), (0, 0, 4, 4)).unwrap();
        nv12_at(
            &[0, 0, 255, 255].repeat(4),
            2,
            2,
            &mut output,
            (8, 4),
            (4, 2, 4, 2),
        )
        .unwrap();
        assert_eq!(&output[..8], &[235, 235, 235, 235, 16, 16, 16, 16]);
        assert_eq!(&output[16..24], &[235, 235, 235, 235, 82, 82, 82, 82]);
        assert_eq!(&output[32..40], &[128; 8]);
        assert_eq!(&output[40..], &[128, 128, 128, 128, 90, 240, 90, 240]);
        // A place past the edge, or an odd one, is refused.
        assert!(nv12_at(&[0; 16], 2, 2, &mut output, (8, 4), (6, 0, 4, 4)).is_err());
        assert!(nv12_at(&[0; 16], 2, 2, &mut output, (8, 4), (1, 0, 4, 4)).is_err());
    }

    #[test]
    fn bgra_color_order_range_and_letterboxing_match_nv12() {
        let mut output = vec![0; 24];
        nv12(&[0, 0, 255, 255].repeat(4), 2, 2, &mut output, 4, 4).unwrap();
        assert_eq!(&output[..16], &[82; 16]);
        assert_eq!(&output[16..], &[90, 240, 90, 240, 90, 240, 90, 240]);
        nv12(&[255, 255, 255, 255].repeat(8), 2, 4, &mut output, 4, 4).unwrap();
        assert_eq!(&output[..4], &[235, 235, 16, 16]);
        assert!(output[16..].iter().all(|value| *value == 128));
        assert!(nv12(&[0; 3], 2, 2, &mut output, 3, 4).is_err());
        assert!(nv12(&[0; 16], 2, 2, &mut output, 3, 4).is_err());
    }

    /// The original per-pixel conversion, kept as the reference the faster one must match exactly.
    fn reference(bgra: &[u8], sw: u32, sh: u32, output: &mut [u8], w: u32, h: u32) {
        let (fw, fh) = if u64::from(sw) * u64::from(h) > u64::from(sh) * u64::from(w) {
            (
                w,
                ((u64::from(sh) * u64::from(w) / u64::from(sw)) as u32).max(2) & !1,
            )
        } else {
            (
                ((u64::from(sw) * u64::from(h) / u64::from(sh)) as u32).max(2) & !1,
                h,
            )
        };
        let ox = ((w - fw) / 2) & !1;
        let oy = ((h - fh) / 2) & !1;
        let y_size = (w * h) as usize;
        output[..y_size].fill(16);
        output[y_size..].fill(128);
        let pixel = |x: u32, y: u32| {
            let sx = u64::from(x) * u64::from(sw) / u64::from(fw);
            let sy = u64::from(y) * u64::from(sh) / u64::from(fh);
            let offset = ((sy * u64::from(sw) + sx) * 4) as usize;
            [
                i32::from(bgra[offset + 2]),
                i32::from(bgra[offset + 1]),
                i32::from(bgra[offset]),
            ]
        };
        for y in (0..fh).step_by(2) {
            for x in (0..fw).step_by(2) {
                let mut rgb = [0; 3];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let [r, g, b] = pixel(x + dx, y + dy);
                        output[((oy + y + dy) * w + ox + x + dx) as usize] =
                            (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
                        rgb[0] += r;
                        rgb[1] += g;
                        rgb[2] += b;
                    }
                }
                let [r, g, b] = rgb.map(|v| v / 4);
                let offset = y_size + (((oy + y) / 2) * w + ox + x) as usize;
                output[offset] =
                    (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
                output[offset + 1] =
                    (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            }
        }
    }

    #[test]
    fn the_fast_conversion_matches_the_reference_exactly() {
        // Same size, scaled down, letterboxed both ways, and large enough to use several threads.
        for (sw, sh, w, h) in [
            (64u32, 36u32, 64u32, 36u32),
            (1366, 768, 1280, 720),
            (1440, 900, 1440, 900),
            (1080, 1920, 1920, 1080),
            (3000, 1000, 1920, 1080),
        ] {
            let bgra: Vec<u8> = (0..sw * sh * 4)
                .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                .collect();
            let mut fast = vec![0; (w * h * 3 / 2) as usize];
            let mut slow = vec![0; (w * h * 3 / 2) as usize];
            nv12(&bgra, sw, sh, &mut fast, w, h).unwrap();
            reference(&bgra, sw, sh, &mut slow, w, h);
            assert!(fast == slow, "{sw}x{sh} into {w}x{h}");
        }
    }
}
