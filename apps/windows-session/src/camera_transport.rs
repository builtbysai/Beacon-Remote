//! The viewer's camera on the one connection (roadmap M6, ADR 0073): while the person at the viewer has their camera on
//! (the worker opens the `beacon-camera-v1` lane only then), its frames are put together, decoded here as the owner and
//! shown on a virtual camera. The camera goes when the lane closes, the connection's authority lapses or sharing
//! pauses. The only thing sent back is the request for a keyframe after a gap.
use crate::channel::Channel;
use beacon_remote_session::{camera_decode::Decoder, camera_wire::Assembler};
use bytes::BytesMut;
use std::sync::mpsc::{sync_channel, Receiver, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use webrtc::data_channel::DataChannelEvent;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Messages waiting for the decoder at most: a computer that cannot keep up loses frames, it does not fall behind.
const QUEUE: usize = 16;
/// A viewer is asked for a keyframe at most this often.
const KEY_GAP: Duration = Duration::from_millis(500);

/// Where the pictures go. Dropping it takes the camera away from the computer's programs.
pub trait Screen {
    fn show(&mut self, width: u16, height: u16, nv12: &[u8]) -> Result<(), Error>;
}
/// Makes the camera, on the thread that will use it.
pub type OpenScreen = Arc<dyn Fn() -> Result<Box<dyn Screen>, Error> + Send + Sync>;

impl Screen for beacon_camera_source::add::Camera {
    fn show(&mut self, width: u16, height: u16, nv12: &[u8]) -> Result<(), Error> {
        beacon_camera_source::add::Camera::show(self, width.into(), height.into(), nv12);
        Ok(())
    }
}
/// This computer's virtual camera, or None where there is none: Windows 10, or not registered by the installer.
pub fn screen() -> Option<OpenScreen> {
    beacon_camera_source::add::available().then(|| {
        Arc::new(|| Ok(Box::new(beacon_camera_source::add::Camera::add()?) as Box<dyn Screen>))
            as OpenScreen
    })
}

/// The lane's messages turned into pictures.
struct Pictures {
    assembler: Assembler,
    decoder: Option<(u16, u16, Decoder)>,
}
impl Pictures {
    fn new() -> Self {
        Self {
            assembler: Assembler::default(),
            decoder: None,
        }
    }
    /// Shows what this message completed. True when only a keyframe can continue the picture. An error is the
    /// screen's; bad messages and undecodable frames only cost the picture until the next keyframe.
    fn receive(&mut self, message: &[u8], screen: &mut dyn Screen) -> Result<bool, Error> {
        for frame in self.assembler.push(message).unwrap_or_default() {
            let (width, height) = (frame.width, frame.height);
            if !matches!(&self.decoder, Some((w, h, _)) if (*w, *h) == (width, height)) {
                self.decoder = None;
                if frame.key {
                    self.decoder = Decoder::new(width, height)
                        .ok()
                        .map(|decoder| (width, height, decoder));
                }
            }
            let decoded = match &mut self.decoder {
                Some((_, _, decoder)) => decoder.decode(&frame.bytes, frame.time_ms),
                None => Err("No keyframe at this size".into()),
            };
            match decoded {
                Ok(pictures) => {
                    for picture in pictures {
                        screen.show(width, height, &picture)?;
                    }
                }
                Err(_) => {
                    self.decoder = None;
                    self.assembler.lost();
                    break;
                }
            }
        }
        Ok(self.assembler.needs_key())
    }
}

/// Runs on its own thread until the lane's end of `messages` goes.
fn show(
    messages: Receiver<BytesMut>,
    want_key: tokio::sync::mpsc::Sender<()>,
    open: OpenScreen,
) -> Result<(), Error> {
    let mut screen = open()?;
    let mut pictures = Pictures::new();
    // The viewer starts with a keyframe by itself.
    let mut asked = Instant::now();
    while let Ok(message) = messages.recv() {
        if pictures.receive(&message, screen.as_mut())? && asked.elapsed() >= KEY_GAP {
            asked = Instant::now();
            let _ = want_key.try_send(());
        }
    }
    Ok(())
}

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
    open: OpenScreen,
) -> tokio::task::JoinHandle<()> {
    // The viewer may turn its camera off and on again on one connection: the lane closes and opens again.
    tokio::spawn(async move { while serve(&lane, &authority, &open).await {} })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve(
    lane: &Arc<dyn Channel>,
    authority: &crate::input_transport::Authority,
    open: &OpenScreen,
) -> bool {
    let allowed = || authority.live() && !crate::pause::is_paused();
    let (want_key, mut key_wanted) = tokio::sync::mpsc::channel::<()>(1);
    let mut camera = None;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let again = loop {
        tokio::select! {
            _ = tick.tick() => {
                let ended = camera.as_ref().is_some_and(
                    |(_, task): &(_, tokio::task::JoinHandle<()>)| task.is_finished(),
                );
                if camera.is_some() && (ended || !allowed()) {
                    // Closing the lane is also what turns the viewer's own camera off.
                    let _ = lane.close().await;
                    break true;
                }
            }
            Some(()) = key_wanted.recv() => {
                let _ = tokio::time::timeout(Duration::from_millis(250), lane.send_text("key")).await;
            }
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnOpen) if camera.is_none() => {
                    if !allowed() {
                        let _ = lane.close().await;
                        continue;
                    }
                    let (messages, incoming) = sync_channel::<BytesMut>(QUEUE);
                    let (want_key, open) = (want_key.clone(), open.clone());
                    camera = Some((messages, tokio::task::spawn_blocking(move || {
                        if let Err(error) = show(incoming, want_key, open) {
                            println!("The viewer's camera stopped: {error}");
                        }
                    })));
                    println!("The viewer's camera is on.");
                }
                Some(DataChannelEvent::OnMessage(message)) if !message.is_string => {
                    if let Some((messages, _)) = &camera {
                        if let Err(TrySendError::Disconnected(_)) = messages.try_send(message.data) {
                            let _ = lane.close().await;
                            break true;
                        }
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => break true,
                None => break false,
                Some(_) => {}
            },
        }
    };
    if let Some((messages, task)) = camera {
        drop(messages);
        let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        println!("The viewer's camera is off.");
    }
    again
}

#[cfg(test)]
mod tests {
    use super::*;
    use beacon_remote_session::{camera_wire, encoder::Encoder};

    #[derive(Default)]
    struct Shown(Vec<(u16, u16, usize)>);
    impl Screen for Shown {
        fn show(&mut self, width: u16, height: u16, nv12: &[u8]) -> Result<(), Error> {
            self.0.push((width, height, nv12.len()));
            Ok(())
        }
    }

    /// Frames as the browser sends them: Baseline H.264 in one part each, the first a keyframe.
    fn camera(width: u16, height: u16, first: u32, count: u32) -> Vec<Vec<u8>> {
        let mut encoder = Encoder::software(width.into(), height.into(), 30, 1_500_000).unwrap();
        let picture = vec![128u8; usize::from(width) * usize::from(height) * 3 / 2];
        (0..count)
            .flat_map(|index| encoder.encode(&picture, index.into()).unwrap())
            .enumerate()
            .map(|(index, packet)| {
                let number = first + index as u32;
                let mut message = vec![camera_wire::VERSION, u8::from(index == 0), 0, 1];
                message.extend(number.to_le_bytes());
                message.extend(width.to_le_bytes());
                message.extend(height.to_le_bytes());
                message.extend((number * 33).to_le_bytes());
                message.extend(&packet.bytes);
                message
            })
            .collect()
    }

    #[test]
    fn the_picture_follows_a_new_size_and_recovers_from_a_lost_frame() {
        let (mut pictures, mut shown) = (Pictures::new(), Shown::default());
        for message in camera(640, 480, 1, 6) {
            assert!(!pictures.receive(&message, &mut shown).unwrap());
        }
        assert!(shown.0.len() >= 4);
        assert!(shown.0.iter().all(|one| *one == (640, 480, 460_800)));
        // Another size: the browser starts a new encoder, so it begins with a keyframe.
        shown.0.clear();
        for message in camera(1280, 720, 7, 6) {
            pictures.receive(&message, &mut shown).unwrap();
        }
        assert!(shown.0.contains(&(1280, 720, 1_382_400)));
        // A lost frame: nothing more is shown and a keyframe is asked for, until one arrives.
        let mut asked = false;
        for message in &camera(1280, 720, 13, 8)[1..] {
            shown.0.clear();
            asked = pictures.receive(message, &mut shown).unwrap();
        }
        assert!(asked && shown.0.is_empty());
        for message in camera(640, 480, 40, 6) {
            asked = pictures.receive(&message, &mut shown).unwrap();
        }
        assert!(!asked && !shown.0.is_empty());
    }
}
