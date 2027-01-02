//! Tunnels to ports on the owner's one connection (ADR 0082). The worker opens the `beacon-ports-v1` lane only when the
//! viewer asks. This side connects as the signed-in owner, with this process's own (unelevated) rights. The messages are in
//! `port_wire`. Neither the target nor anything that passes is ever logged.
use crate::channel::Channel;
use beacon_remote_session::port_wire::*;
use bytes::BytesMut;
use std::{sync::Arc, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
};
use webrtc::data_channel::DataChannelEvent;

const CONNECT_WAIT: Duration = Duration::from_secs(10);
const NEXT_ADDRESS: Duration = Duration::from_millis(150);

/// A host's name or address and a port, nothing else.
fn target(payload: &[u8]) -> Option<(String, u16)> {
    let (port, host) = payload.split_first_chunk::<2>()?;
    let port = u16::from_be_bytes(*port);
    let host = std::str::from_utf8(host).ok()?;
    let plain = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    (plain && port != 0).then(|| (host.to_owned(), port))
}

/// The first address of this name that answers. Windows needs two seconds to give up on a local port nobody listens on, and
/// "localhost" is `::1` before it is `127.0.0.1`, so the next address does not wait for the one before it to fail.
async fn connect(to: (String, u16)) -> Option<TcpStream> {
    let mut tries = tokio::task::JoinSet::new();
    for (place, address) in tokio::net::lookup_host(to).await.ok()?.take(8).enumerate() {
        tries.spawn(async move {
            tokio::time::sleep(NEXT_ADDRESS * place as u32).await;
            TcpStream::connect(address).await
        });
    }
    while let Some(tried) = tries.join_next().await {
        if let Ok(Ok(stream)) = tried {
            return Some(stream);
        }
    }
    None
}

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    // The viewer may close its tunnels and open one again on one connection.
    tokio::spawn(async move {
        while serve(
            &lane,
            || authority.live() && !crate::pause::is_paused(),
            || authority.ended(),
        )
        .await
        {}
    })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve(
    lane: &Arc<dyn Channel>,
    serving: impl Fn() -> bool,
    ended: impl Fn() -> bool,
) -> bool {
    let mut open = false;
    let mut connections = Connections::default();
    let (out, mut to_send) = mpsc::channel::<Vec<u8>>(32);
    let (go, going) = watch::channel(serving());
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let again = loop {
        tokio::select! {
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnOpen) => {
                    open = true;
                    note("tunnel opened");
                }
                Some(DataChannelEvent::OnMessage(message)) if open && !message.is_string => {
                    let Some((id, kind, payload)) = parse(&message.data) else { continue };
                    let rdp = kind == OPEN_RDP;
                    let answer = if kind != OPEN && !rdp {
                        connections.take(id, kind, payload)
                    } else if connections.has(id) {
                        None
                    } else if !serving() {
                        Some(frame(id, CLOSE, &[LOCKED]))
                    } else if connections.full() {
                        Some(frame(id, CLOSE, &[TOO_MANY]))
                    } else if let Some(to) = target(payload) {
                        let (out, going) = (out.clone(), going.clone());
                        let to_name = to.clone();
                        connections.start(id, |carried| async move {
                            let connected = tokio::time::timeout(CONNECT_WAIT, connect(to)).await;
                            let Ok(Some(stream)) = connected else {
                                let _ = out.send(frame(id, CLOSE, &[REFUSED])).await;
                                return;
                            };
                            let _ = stream.set_nodelay(true);
                            if out.send(frame(id, OPENED, &[])).await.is_ok() {
                                if rdp {
                                    beacon_remote_session::rdp_path::clean_path(carried, stream, to_name, out, going).await;
                                } else {
                                    carried.carry(stream, out, going).await;
                                }
                            }
                        });
                        None
                    } else {
                        Some(frame(id, CLOSE, &[REFUSED]))
                    };
                    if let Some(answer) = answer {
                        let _ = lane.send(BytesMut::from(&answer[..])).await;
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => break true,
                None => break false,
                Some(_) => {}
            },
            Some(message) = to_send.recv() => {
                if let Some((id, CLOSE, _)) = parse(&message) {
                    connections.remove(id);
                }
                let _ = lane.send(BytesMut::from(&message[..])).await;
            }
            _ = tick.tick() => {
                if ended() {
                    connections.clear();
                }
                let now = serving();
                go.send_if_modified(|go| std::mem::replace(go, now) != now);
            }
        }
    };
    if open {
        note("tunnel closed");
    }
    again
}

#[cfg(not(test))]
fn note(text: &str) {
    crate::relay_host::note(text);
}
#[cfg(test)]
fn note(_: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[tokio::test]
    async fn localhost_answers_without_waiting_for_its_unused_address() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let started = std::time::Instant::now();
        assert!(connect(("localhost".into(), port)).await.is_some());
        assert!(started.elapsed() < Duration::from_millis(1_500));
        drop(listener);
        assert!(connect(("127.0.0.1".into(), port)).await.is_none());
    }

    /// Both ends of a lane, in memory.
    struct Pair {
        in_: tokio::sync::Mutex<mpsc::UnboundedReceiver<DataChannelEvent>>,
        out: mpsc::UnboundedSender<Vec<u8>>,
    }
    #[async_trait::async_trait]
    impl Channel for Pair {
        async fn send_text(&self, _: &str) -> std::io::Result<()> {
            Ok(())
        }
        async fn send(&self, data: BytesMut) -> std::io::Result<()> {
            self.out
                .send(data.to_vec())
                .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
        }
        async fn poll(&self) -> Option<DataChannelEvent> {
            self.in_.lock().await.recv().await
        }
        async fn close(&self) -> std::io::Result<()> {
            Ok(())
        }
        async fn set_buffered_amount_high_threshold(&self, _: u32) -> std::io::Result<()> {
            Ok(())
        }
        async fn set_buffered_amount_low_threshold(&self, _: u32) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Viewer {
        to: mpsc::UnboundedSender<DataChannelEvent>,
        from: mpsc::UnboundedReceiver<Vec<u8>>,
        unlocked: Arc<AtomicBool>,
    }
    impl Viewer {
        fn start() -> Self {
            let (to, in_) = mpsc::unbounded_channel();
            let (out, from) = mpsc::unbounded_channel();
            let unlocked = Arc::new(AtomicBool::new(true));
            let state = unlocked.clone();
            let lane: Arc<dyn Channel> = Arc::new(Pair {
                in_: tokio::sync::Mutex::new(in_),
                out,
            });
            tokio::spawn(
                async move { serve(&lane, || state.load(Ordering::Acquire), || false).await },
            );
            to.send(DataChannelEvent::OnOpen).unwrap();
            Self { to, from, unlocked }
        }
        fn send(&self, id: u32, kind: u8, payload: &[u8]) {
            let message = webrtc::data_channel::RTCDataChannelMessage {
                is_string: false,
                data: BytesMut::from(&frame(id, kind, payload)[..]),
            };
            self.to.send(DataChannelEvent::OnMessage(message)).unwrap();
        }
        fn open(&self, id: u32, port: u16) {
            self.send(id, OPEN, &[&port.to_be_bytes()[..], b"127.0.0.1"].concat());
        }
        async fn next(&mut self) -> (u32, u8, Vec<u8>) {
            let message = tokio::time::timeout(Duration::from_secs(15), self.from.recv())
                .await
                .expect("an answer")
                .unwrap();
            let (id, kind, payload) = parse(&message).unwrap();
            (id, kind, payload.to_vec())
        }
    }

    #[tokio::test]
    async fn bytes_pass_both_ways_and_each_way_ends_by_itself() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut viewer = Viewer::start();
        viewer.open(7, listener.local_addr().unwrap().port());
        let (mut socket, _) = listener.accept().await.unwrap();
        assert_eq!(viewer.next().await, (7, OPENED, vec![]));
        viewer.send(7, DATA, b"question");
        viewer.send(7, END, &[]);
        let mut asked = Vec::new();
        socket.read_to_end(&mut asked).await.unwrap();
        assert_eq!(asked, b"question");
        assert_eq!(
            viewer.next().await,
            (7, CREDIT, 8u32.to_be_bytes().to_vec())
        );
        // The question's end did not cut off the answer.
        socket.write_all(b"answer").await.unwrap();
        drop(socket);
        assert_eq!(viewer.next().await, (7, DATA, b"answer".to_vec()));
        assert_eq!(viewer.next().await, (7, END, vec![]));
        assert_eq!(viewer.next().await, (7, CLOSE, vec![DONE]));
    }

    #[tokio::test]
    async fn what_came_before_the_close_still_arrives() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut viewer = Viewer::start();
        viewer.open(1, listener.local_addr().unwrap().port());
        let (mut socket, _) = listener.accept().await.unwrap();
        assert_eq!(viewer.next().await.1, OPENED);
        for _ in 0..16 {
            viewer.send(1, DATA, &[7; 16 * 1024]);
        }
        viewer.send(1, CLOSE, &[DONE]);
        // A program that is slow to read.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut got = Vec::new();
        socket.read_to_end(&mut got).await.unwrap();
        assert_eq!(got.len(), WINDOW);
    }

    #[tokio::test]
    async fn an_endless_sender_waits_for_the_viewer() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut viewer = Viewer::start();
        viewer.open(1, listener.local_addr().unwrap().port());
        let (mut socket, _) = listener.accept().await.unwrap();
        tokio::spawn(async move { while socket.write_all(&[1; 4096]).await.is_ok() {} });
        assert_eq!(viewer.next().await.1, OPENED);
        let mut got = 0;
        while got < WINDOW {
            got += viewer.next().await.2.len();
        }
        assert_eq!(got, WINDOW);
        let quiet = tokio::time::timeout(Duration::from_millis(400), viewer.from.recv()).await;
        assert!(quiet.is_err(), "nothing more until some was shown");
        viewer.send(1, CREDIT, &1000u32.to_be_bytes());
        let mut more = 0;
        while more < 1000 {
            more += viewer.next().await.2.len();
        }
        assert_eq!(more, 1000);
    }

    #[tokio::test]
    async fn while_locked_nothing_opens_or_passes_and_nothing_is_lost() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut viewer = Viewer::start();
        viewer.open(1, port);
        let (mut socket, _) = listener.accept().await.unwrap();
        assert_eq!(viewer.next().await.1, OPENED);
        viewer.unlocked.store(false, Ordering::Release);
        tokio::time::sleep(Duration::from_millis(300)).await;
        viewer.open(2, port);
        assert_eq!(viewer.next().await, (2, CLOSE, vec![LOCKED]));
        viewer.send(1, DATA, b"later");
        let mut buffer = [0u8; 5];
        let early =
            tokio::time::timeout(Duration::from_millis(400), socket.read_exact(&mut buffer)).await;
        assert!(early.is_err(), "nothing passes a locked desktop");
        viewer.unlocked.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buffer, b"later");
    }

    #[tokio::test]
    async fn what_cannot_be_reached_or_breaks_the_rules_is_closed() {
        // A port nobody listens on.
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let mut viewer = Viewer::start();
        viewer.open(1, port);
        assert_eq!(viewer.next().await, (1, CLOSE, vec![REFUSED]));
        viewer.send(2, OPEN, b"\0\0name");
        assert_eq!(viewer.next().await, (2, CLOSE, vec![REFUSED]));
        // More than the window allows.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        viewer.open(3, listener.local_addr().unwrap().port());
        let _socket = listener.accept().await.unwrap();
        assert_eq!(viewer.next().await.1, OPENED);
        viewer.send(3, DATA, &vec![0; WINDOW + 1]);
        assert_eq!(viewer.next().await, (3, CLOSE, vec![DONE]));
    }

    #[test]
    fn only_a_plain_host_and_a_port_are_taken() {
        let of = |port: u16, host: &[u8]| target(&[&port.to_be_bytes()[..], host].concat());
        assert_eq!(of(80, b"router.lan"), Some(("router.lan".into(), 80)));
        assert_eq!(of(80, b"fe80::1"), Some(("fe80::1".into(), 80)));
        for refused in [&b""[..], b"a b", b"\\\\server", b"http://x/", b"\xff"] {
            assert_eq!(of(80, refused), None);
        }
        assert_eq!(of(0, b"x"), None);
        assert_eq!(target(&[1]), None);
    }
}
