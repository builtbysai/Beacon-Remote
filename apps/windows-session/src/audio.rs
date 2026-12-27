//! Sharing what this computer is playing (ADR 0044): capture of the default speakers' output through WASAPI loopback,
//! encoded as 20 ms Opus packets. It exists only for a session whose person ticked "also share this computer's
//! sound" in the consent window, and stops when the session does. Microphones are never opened.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::Sender;

pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME: usize = 960; // 20 ms per channel
const CHANNELS: usize = 2;
const BYTES_PER_FRAME: usize = FRAME * CHANNELS * 2;
// If the capture falls this far behind real time, the oldest sound is dropped rather than played late.
const MAX_BACKLOG: usize = BYTES_PER_FRAME * 10;

/// Converts little-endian 16-bit stereo bytes (one 20 ms frame) to samples.
pub fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect()
}

/// Loopback capture delivers nothing while nothing plays. After this long without any, silence is sent instead; sooner,
/// the next piece is only late and is waited for (silence in its place is heard as a click).
const QUIET_AFTER: Duration = Duration::from_millis(60);
/// How often to look whether Windows plays through another device now.
const DEVICE_CHECK: Duration = Duration::from_secs(1);

/// Takes one frame from the front of `queue`. Less than a frame stays for the rest of it, unless nothing plays any more
/// (`quiet`): then it is filled up with silence, so the stream's clock stays steady.
pub fn next_frame(queue: &mut VecDeque<u8>, quiet: bool) -> Option<Vec<i16>> {
    if queue.len() < BYTES_PER_FRAME {
        if !quiet {
            return None;
        }
        queue.resize(BYTES_PER_FRAME, 0);
    }
    let bytes: Vec<u8> = queue.drain(..BYTES_PER_FRAME).collect();
    Some(samples(&bytes))
}

/// Drops the oldest sound when more than `MAX_BACKLOG` has built up.
pub fn trim(queue: &mut VecDeque<u8>) {
    if queue.len() > MAX_BACKLOG {
        let excess = queue.len() - MAX_BACKLOG;
        // Whole frames only, so channels stay aligned.
        queue.drain(..excess - excess % BYTES_PER_FRAME);
    }
}

/// Runs [`run`] for as long as `wanted` says, again after a failure or a change of the playing device: a computer whose
/// speakers went away for a moment gets its sound back. A failure is told once until it works again.
#[cfg(windows)]
pub fn keep_running(
    wanted: impl Fn() -> bool,
    flowing: impl Fn() -> bool,
    packets: &Sender<Vec<u8>>,
) {
    let mut told = false;
    while wanted() {
        if !flowing() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let began = Instant::now();
        let result = run(|| wanted() && flowing(), packets.clone());
        told &= began.elapsed() < Duration::from_secs(5);
        if let Err(error) = result {
            if !told {
                println!("Sound sharing interrupted, trying again: {error}");
                beacon_remote_core::failures::failed(&format!("sound interrupted: {error}"), "");
                told = true;
            }
            for _ in 0..10 {
                if wanted() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

/// Runs until `keep_going` says stop or the receiver is gone: captures the speakers' output and sends Opus packets,
/// one per 20 ms. Blocking; run it on its own thread.
#[cfg(windows)]
pub fn run(
    keep_going: impl Fn() -> bool,
    packets: Sender<Vec<u8>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use wasapi::{initialize_mta, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
    initialize_mta().ok()?;
    let enumerator = DeviceEnumerator::new()?;
    // Capturing from a render device is loopback: what the speakers are playing.
    let device = enumerator.get_default_device(Direction::Render)?;
    let mut client = device.get_iaudioclient()?;
    let format = WaveFormat::new(
        16,
        16,
        SampleType::Int,
        SAMPLE_RATE as usize,
        CHANNELS,
        None,
    );
    let (default_period, _) = client.get_device_period()?;
    client.initialize_client(
        &format,
        Direction::Capture,
        StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: default_period,
        },
        None,
    )?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    let mut encoder = opus::Encoder::new(
        SAMPLE_RATE,
        opus::Channels::Stereo,
        opus::Application::Audio,
    )?;
    encoder.set_bitrate(opus::Bitrate::Bits(64_000))?;
    let mut queue: VecDeque<u8> = VecDeque::with_capacity(BYTES_PER_FRAME * 16);
    let mut out = vec![0u8; 1500];
    let playing_on = device.get_id()?;
    let mut heard = Instant::now();
    let mut looked = Instant::now();
    let mut silence_due = Instant::now();
    client.start_stream()?;
    let result = (|| -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        while keep_going() {
            // A timeout just means nothing was played in that slice.
            let _ = event.wait_for_event(10);
            let before = queue.len();
            capture.read_from_device_to_deque(&mut queue)?;
            if queue.len() > before {
                heard = Instant::now();
            }
            trim(&mut queue);
            // The device's own clock sets the pace while something plays, ours while nothing does.
            loop {
                let quiet = heard.elapsed() >= QUIET_AFTER && silence_due <= Instant::now();
                let Some(pcm) = next_frame(&mut queue, quiet) else {
                    break;
                };
                silence_due = Instant::now() + Duration::from_millis(20);
                let length = encoder.encode(&pcm, &mut out)?;
                // A full channel means the connection cannot keep up; late sound is worse than missing sound.
                if let Err(error) = packets.try_send(out[..length].to_vec()) {
                    if matches!(error, tokio::sync::mpsc::error::TrySendError::Closed(_)) {
                        return Ok(());
                    }
                }
            }
            // Headphones plugged in, another speaker chosen: the caller starts again on the new one.
            if looked.elapsed() >= DEVICE_CHECK {
                looked = Instant::now();
                if enumerator.get_default_device(Direction::Render)?.get_id()? != playing_on {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    })();
    let _ = client.stop_stream();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_piece_is_waited_for_and_silence_comes_only_when_nothing_plays() {
        let mut queue: VecDeque<u8> = VecDeque::new();
        // Nothing playing: silence, one frame's worth of samples.
        let silent = next_frame(&mut queue, true).unwrap();
        assert_eq!(silent.len(), FRAME * CHANNELS);
        assert!(silent.iter().all(|sample| *sample == 0));
        // One and a half frames of sound: one frame out, the half waits for its rest.
        queue.extend(std::iter::repeat_n(
            0x34u8,
            BYTES_PER_FRAME + BYTES_PER_FRAME / 2,
        ));
        assert_eq!(next_frame(&mut queue, false).unwrap()[0], 0x3434);
        assert!(next_frame(&mut queue, false).is_none());
        assert_eq!(queue.len(), BYTES_PER_FRAME / 2);
        // The sound ended there: the half is still played, then silence.
        let last = next_frame(&mut queue, true).unwrap();
        assert_eq!((last[0], last[FRAME * CHANNELS - 1]), (0x3434, 0));
        assert!(queue.is_empty());
    }

    #[test]
    fn a_backlog_is_trimmed_in_whole_frames() {
        let mut queue: VecDeque<u8> = VecDeque::new();
        queue.extend(std::iter::repeat_n(
            1u8,
            MAX_BACKLOG + BYTES_PER_FRAME * 3 + 17,
        ));
        trim(&mut queue);
        assert!(queue.len() <= MAX_BACKLOG + 17);
        assert_eq!(
            (MAX_BACKLOG + BYTES_PER_FRAME * 3 + 17 - queue.len()) % BYTES_PER_FRAME,
            0
        );
    }

    #[test]
    fn opus_round_trips_a_frame_at_the_stream_rate() {
        let mut encoder = opus::Encoder::new(
            SAMPLE_RATE,
            opus::Channels::Stereo,
            opus::Application::Audio,
        )
        .unwrap();
        let mut decoder = opus::Decoder::new(SAMPLE_RATE, opus::Channels::Stereo).unwrap();
        let pcm: Vec<i16> = (0..FRAME * CHANNELS)
            .map(|index| ((index as f32 / 20.0).sin() * 8000.0) as i16)
            .collect();
        let mut packet = vec![0u8; 1500];
        let length = encoder.encode(&pcm, &mut packet).unwrap();
        assert!(length > 3 && length < 1000);
        let mut decoded = vec![0i16; FRAME * CHANNELS];
        assert_eq!(
            decoder
                .decode(&packet[..length], &mut decoded, false)
                .unwrap(),
            FRAME
        );
    }
}

/// Whether this computer may send its sound to the viewer right now (P1-9). Every condition must hold: the
/// viewer is connected, its lease is still live, sharing is not paused, and the connection is still the current
/// generation. Any one of them failing stops the sound at once, and nothing else can restart it.
pub fn may_send(
    connected: bool,
    lease_live: bool,
    paused: bool,
    muted: bool,
    current_generation: bool,
) -> bool {
    connected && lease_live && !paused && !muted && current_generation
}

static MUTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The owner muted this computer's sound toward the viewer. Muting keeps the session and video running and only
/// stops sound. It is cleared when the owner unmutes or the process restarts.
pub fn set_muted(on: bool) {
    MUTED.store(on, std::sync::atomic::Ordering::Release);
}

pub fn muted() -> bool {
    MUTED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(test)]
mod gate_tests {
    use super::may_send;

    #[test]
    fn sound_is_sent_only_when_every_condition_holds() {
        assert!(may_send(true, true, false, false, true));
        assert!(
            !may_send(false, true, false, false, true),
            "viewer disconnected"
        );
        assert!(!may_send(true, false, false, false, true), "lease ended");
        assert!(!may_send(true, true, true, false, true), "sharing paused");
        assert!(!may_send(true, true, false, true, true), "muted");
        assert!(
            !may_send(true, true, false, false, false),
            "an older connection"
        );
    }

    #[test]
    fn mute_is_a_flag_the_gate_reads() {
        super::set_muted(true);
        assert!(super::muted());
        super::set_muted(false);
        assert!(!super::muted());
    }
}
