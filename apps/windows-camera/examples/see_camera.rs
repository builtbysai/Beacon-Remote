//! Lab only: what a program on the computer sees of the viewer's camera, found and opened the way Teams or Zoom does.
//! `see_camera [seconds]` prints one JSON line: every camera's name, and for "Beacon Remote camera" how many pictures
//! came, the lightest and darkest average brightness, and the last picture's contrast. Saves nothing.
#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use std::time::{Duration, Instant};
    use windows::core::PWSTR;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
    let seconds = std::env::args()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(5);
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut wanted = None;
        MFCreateAttributes(&mut wanted, 1)?;
        let wanted = wanted.unwrap();
        wanted.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
        let (mut names, mut ours) = (Vec::new(), None);
        for index in 0..count as usize {
            let Some(device) = list.add(index).read() else {
                continue;
            };
            let (mut text, mut length) = (PWSTR::null(), 0);
            device.GetAllocatedString(
                &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
                &mut text,
                &mut length,
            )?;
            let name = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0.cast()));
            if name.starts_with("Beacon Remote camera") {
                ours = Some(device);
            }
            names.push(name);
        }
        CoTaskMemFree(Some(list.cast()));
        let (mut pictures, mut dark, mut light, mut contrast) = (0u32, 255u64, 0u64, 0u8);
        if let Some(device) = ours {
            let source: IMFMediaSource = device.ActivateObject()?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, None)?;
            let end = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < end {
                let (mut flags, mut sample) = (0, None);
                let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
                reader.ReadSample(video, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut memory, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut memory, None, Some(&mut length))?;
                // NV12: the first two thirds are brightness.
                let bright = std::slice::from_raw_parts(memory, length as usize * 2 / 3);
                let average =
                    bright.iter().map(|b| u64::from(*b)).sum::<u64>() / bright.len().max(1) as u64;
                contrast = bright.iter().max().unwrap_or(&0) - bright.iter().min().unwrap_or(&0);
                buffer.Unlock()?;
                pictures += 1;
                dark = dark.min(average);
                light = light.max(average);
            }
            source.Shutdown()?;
        }
        println!("{{\"cameras\":{names:?},\"pictures\":{pictures},\"seconds\":{seconds},\"darkest\":{dark},\"lightest\":{light},\"contrast\":{contrast}}}");
        MFShutdown()
    }
}
#[cfg(not(windows))]
fn main() {}
