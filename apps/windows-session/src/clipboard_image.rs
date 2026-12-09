//! Images on the interactive user's clipboard (roadmap M2, ADR 0060). A viewer gets and gives PNG: reading prefers
//! the "PNG" format a program put there and otherwise turns the device-independent bitmap (`CF_DIBV5`/`CF_DIB`) into
//! PNG; writing sets "PNG" with the bytes as given and a 32-bit `CF_DIBV5` decoded by Windows Imaging Component, so
//! programs that know only bitmaps can paste it too. Sizes are bounded before anything is decoded or allocated.
use std::io::Write;
use windows::{
    core::GUID,
    Win32::{
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
            WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
            RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
};

/// PNG bytes moved at most in either direction (the same limit as the phone's clipboard images).
pub const MAX_IMAGE_BYTES: usize = 1_500_000;
/// Pixels on a side at most, so a small but hostile PNG cannot ask for a huge bitmap.
pub const MAX_SIDE: u32 = 8192;
/// Pixels in all at most (64 MB as 32-bit pixels).
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;

const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

fn format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

fn fits(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_SIDE
        && height <= MAX_SIDE
        && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

/// Top-down BGRA pixels from a device-independent bitmap (`BITMAPINFOHEADER` or `BITMAPV5HEADER` first), for the
/// 24- and 32-bit forms programs put on the clipboard. None for anything else or anything that does not add up.
pub fn dib_to_bgra(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let i32_at = |at: usize| Some(i32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let u16_at = |at: usize| Some(u16::from_le_bytes(dib.get(at..at + 2)?.try_into().ok()?));
    let header = u32_at(0)? as usize;
    if header < 40 || header > dib.len() {
        return None;
    }
    let width = i32_at(4)?;
    let height = i32_at(8)?;
    let bits = u16_at(14)?;
    let compression = u32_at(16)?;
    if width <= 0 || height == 0 || !(bits == 24 || bits == 32) {
        return None;
    }
    let (width, top_down, height) = (width as u32, height < 0, height.unsigned_abs());
    if !fits(width, height) {
        return None;
    }
    // BI_BITFIELDS with a plain BITMAPINFOHEADER puts three masks after the header; a V5 header holds them inside.
    let masks = if compression == BI_BITFIELDS && header == 40 {
        12
    } else {
        0
    };
    if compression != BI_RGB && compression != BI_BITFIELDS {
        return None;
    }
    let stride = (width as usize * bits as usize).div_ceil(32) * 4;
    let start = header + masks;
    let pixels = dib.get(start..start.checked_add(stride.checked_mul(height as usize)?)?)?;
    // A 32-bit bitmap whose alpha is all zero means "no alpha": show it opaque.
    let opaque = bits == 24 || pixels.chunks(4).all(|pixel| pixel.get(3) == Some(&0));
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let source_row = if top_down {
            row
        } else {
            height as usize - 1 - row
        };
        let line = &pixels[source_row * stride..source_row * stride + stride];
        for x in 0..width as usize {
            let at = (row * width as usize + x) * 4;
            let from = x * (bits as usize / 8);
            out[at..at + 3].copy_from_slice(&line[from..from + 3]);
            out[at + 3] = if opaque { 255 } else { line[from + 3] };
        }
    }
    Some((width, height, out))
}

/// A PNG of top-down BGRA pixels (8-bit RGBA, no interlace).
pub fn png_from_bgra(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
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
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in bgra.chunks_exact(row) {
        raw.push(0);
        for &[blue, green, red, alpha] in line.as_chunks::<4>().0 {
            raw.extend_from_slice(&[red, green, blue, alpha]);
        }
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = zlib.write_all(&raw);
    let data = zlib.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A `CF_DIBV5` for top-down BGRA pixels: a `BITMAPV5HEADER` with alpha masks, then bottom-up rows (the order most
/// programs expect).
pub fn dibv5_from_bgra(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(124 + bgra.len());
    let put32 = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
    put32(&mut out, 124); // bV5Size
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes()); // positive: bottom-up
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits
    put32(&mut out, BI_BITFIELDS);
    put32(&mut out, bgra.len() as u32); // image size
    put32(&mut out, 2835); // 72 DPI
    put32(&mut out, 2835);
    put32(&mut out, 0); // colours used
    put32(&mut out, 0); // important
    put32(&mut out, 0x00FF_0000); // red mask
    put32(&mut out, 0x0000_FF00); // green
    put32(&mut out, 0x0000_00FF); // blue
    put32(&mut out, 0xFF00_0000); // alpha
    put32(&mut out, 0x7352_4742); // LCS_sRGB ('sRGB')
    out.extend_from_slice(&[0u8; 36]); // endpoints
    put32(&mut out, 0); // gamma red
    put32(&mut out, 0); // green
    put32(&mut out, 0); // blue
    put32(&mut out, 4); // LCS_GM_IMAGES
    put32(&mut out, 0); // profile data
    put32(&mut out, 0); // profile size
    put32(&mut out, 0); // reserved
    let row = width as usize * 4;
    for line in bgra.chunks_exact(row).rev() {
        out.extend_from_slice(line);
    }
    out
}

/// Top-down BGRA pixels of a PNG (or another format Windows Imaging Component reads), within the size limits.
pub fn decode(image: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if image.is_empty() || image.len() > MAX_IMAGE_BYTES {
        return None;
    }
    unsafe {
        // Each call may land on another worker thread: make sure COM is ready on this one (harmless if it is).
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(image).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, &GUID::zeroed(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).ok()?;
        if !fits(width, height) {
            return None;
        }
        let converted = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).ok()?;
        let stride = width * 4;
        let mut pixels = vec![0u8; stride as usize * height as usize];
        converted
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        Some((width, height, pixels))
    }
}

fn open() -> bool {
    for _ in 0..5 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Copies a clipboard format's bytes while the clipboard is open, if present and at most `limit` bytes.
unsafe fn bytes_of(kind: u32, limit: usize) -> Option<Vec<u8>> {
    let handle = unsafe { GetClipboardData(kind) };
    if handle.is_null() {
        return None;
    }
    let global = handle as HGLOBAL;
    let size = unsafe { GlobalSize(global) };
    if size == 0 || size > limit {
        return None;
    }
    let pointer = unsafe { GlobalLock(global) } as *const u8;
    if pointer.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, size) }.to_vec();
    unsafe { GlobalUnlock(global) };
    Some(bytes)
}

/// The clipboard's image as PNG, within `MAX_IMAGE_BYTES`; None when there is none, it is too large, or the
/// clipboard is busy.
pub fn read_png() -> Option<Vec<u8>> {
    if !open() {
        return None;
    }
    let result = unsafe {
        bytes_of(format("PNG"), MAX_IMAGE_BYTES)
            .filter(|png| png.starts_with(b"\x89PNG"))
            .or_else(|| {
                let dib = bytes_of(CF_DIBV5, 4 * MAX_PIXELS as usize + 4096)
                    .or_else(|| bytes_of(CF_DIB, 4 * MAX_PIXELS as usize + 4096))?;
                let (width, height, bgra) = dib_to_bgra(&dib)?;
                Some(png_from_bgra(width, height, &bgra))
            })
    };
    unsafe { CloseClipboard() };
    result.filter(|png| png.len() <= MAX_IMAGE_BYTES)
}

fn global_with(bytes: &[u8]) -> Option<HGLOBAL> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if global.is_null() {
            return None;
        }
        let pointer = GlobalLock(global) as *mut u8;
        if pointer.is_null() {
            GlobalFree(global);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        GlobalUnlock(global);
        Some(global)
    }
}

/// Replaces the clipboard with this image: "PNG" as given and a 32-bit `CF_DIBV5`. False if it cannot be read as an
/// image or the clipboard is busy. The caller has already checked the mode, the approval and the size.
pub fn write_png(png: &[u8]) -> bool {
    let Some((width, height, bgra)) = decode(png) else {
        return false;
    };
    let dib = dibv5_from_bgra(width, height, &bgra);
    let (Some(png_global), Some(dib_global)) = (global_with(png), global_with(&dib)) else {
        return false;
    };
    if !open() {
        unsafe {
            GlobalFree(png_global);
            GlobalFree(dib_global);
        }
        return false;
    }
    unsafe {
        EmptyClipboard();
        // On success the clipboard owns each block; on failure it is still ours to free.
        let png_set = !SetClipboardData(format("PNG"), png_global as _).is_null();
        if !png_set {
            GlobalFree(png_global);
        }
        let dib_set = !SetClipboardData(CF_DIBV5, dib_global as _).is_null();
        if !dib_set {
            GlobalFree(dib_global);
        }
        CloseClipboard();
        png_set || dib_set
    }
}

/// `CF_HDROP` for these files: a `DROPFILES` header (wide names) then the paths, each ending in a zero, and a final
/// zero. Paths must be absolute and exist (the caller took them from what was just received).
pub fn drop_files(paths: &[std::path::PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&20u32.to_le_bytes()); // pFiles: the names follow the 20-byte header
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0u32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        for unit in path.as_os_str().to_string_lossy().encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// Puts these files on the clipboard as a copy (Explorer pastes them). False if the clipboard is busy.
pub fn write_files(paths: &[std::path::PathBuf]) -> bool {
    const CF_HDROP: u32 = 15;
    let Some(list) = global_with(&drop_files(paths)) else {
        return false;
    };
    // "Preferred DropEffect": copy, not move (the files stay where they were received).
    let effect = global_with(&1u32.to_le_bytes());
    if !open() {
        unsafe {
            GlobalFree(list);
            if let Some(effect) = effect {
                GlobalFree(effect);
            }
        }
        return false;
    }
    unsafe {
        EmptyClipboard();
        let set = !SetClipboardData(CF_HDROP, list as _).is_null();
        if !set {
            GlobalFree(list);
        }
        if let Some(effect) = effect {
            if SetClipboardData(format("Preferred DropEffect"), effect as _).is_null() {
                GlobalFree(effect);
            }
        }
        CloseClipboard();
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(width: u32, height: u32) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| {
                let on = (i % width + i / width).is_multiple_of(2);
                if on {
                    [10, 20, 30, 255]
                } else {
                    [200, 100, 50, 128]
                }
            })
            .collect()
    }

    #[test]
    fn a_file_list_is_a_dropfiles_header_and_zero_ended_wide_paths() {
        let list = drop_files(&[
            std::path::PathBuf::from(r"C:\a.txt"),
            std::path::PathBuf::from(r"C:\é.png"),
        ]);
        assert_eq!(&list[..4], &20u32.to_le_bytes());
        assert_eq!(&list[16..20], &1u32.to_le_bytes(), "wide names");
        let units: Vec<u16> = list[20..]
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let text = String::from_utf16(&units).unwrap();
        assert_eq!(text, "C:\\a.txt\0C:\\é.png\0\0");
    }

    #[test]
    fn a_bitmap_goes_to_png_and_back_unchanged() {
        let (width, height) = (5, 3);
        let bgra = checker(width, height);
        let png = png_from_bgra(width, height, &bgra);
        assert!(png.starts_with(b"\x89PNG"));
        let (w, h, back) = decode(&png).expect("Windows Imaging Component reads our PNG");
        assert_eq!((w, h), (width, height));
        assert_eq!(back, bgra);
    }

    #[test]
    fn our_dibv5_is_read_back_as_the_same_pixels() {
        let (width, height) = (4, 3);
        let bgra = checker(width, height);
        let dib = dibv5_from_bgra(width, height, &bgra);
        let (w, h, back) = dib_to_bgra(&dib).unwrap();
        assert_eq!((w, h), (width, height));
        assert_eq!(back, bgra);
    }

    #[test]
    fn a_24_bit_bottom_up_bitmap_with_padded_rows_is_read_opaque() {
        // 2x2, 24-bit, BITMAPINFOHEADER, rows padded to 8 bytes, bottom row first.
        let mut dib = Vec::new();
        for value in [40u32, 2, 2] {
            dib.extend_from_slice(&value.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0u8; 24]);
        dib.extend_from_slice(&[1, 2, 3, 4, 5, 6, 0, 0]); // bottom row
        dib.extend_from_slice(&[7, 8, 9, 10, 11, 12, 0, 0]); // top row
        let (_, _, bgra) = dib_to_bgra(&dib).unwrap();
        assert_eq!(
            bgra,
            [7, 8, 9, 255, 10, 11, 12, 255, 1, 2, 3, 255, 4, 5, 6, 255]
        );
    }

    #[test]
    fn malformed_or_oversize_images_are_refused() {
        assert!(dib_to_bgra(&[0; 10]).is_none());
        let mut huge = dibv5_from_bgra(1, 1, &[0, 0, 0, 0]);
        huge[4..8].copy_from_slice(&100_000i32.to_le_bytes());
        assert!(dib_to_bgra(&huge).is_none(), "wider than the limit");
        let mut short = dibv5_from_bgra(4, 4, &checker(4, 4));
        short.truncate(130);
        assert!(dib_to_bgra(&short).is_none(), "fewer pixels than it claims");
        assert!(decode(b"not an image").is_none());
        assert!(decode(&vec![0u8; MAX_IMAGE_BYTES + 1]).is_none());
    }
}
