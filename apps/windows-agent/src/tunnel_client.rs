//! A tunnel's end on the PC in front (ADR 0082). The page opens a `beaconremote://tunnel?…` link; this process then waits
//! for that page on a loopback WebSocket, and only once the page has shown the link's one-time secret from the right site
//! does it open the port, on 127.0.0.1. It holds no key, reads no other file than this computer's own pairing, has no
//! window, and ends with the page's connection.
use beacon_remote_session::port_wire::*;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_tungstenite::{
    tungstenite::{
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        protocol::WebSocketConfig,
        Message,
    },
    WebSocketStream,
};

/// Time for the page to come: the browser may ask the person first, twice.
const PAGE_WAIT: Duration = Duration::from_secs(120);
const HANDSHAKE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
struct Link {
    /// Where the page looks for this process; the first free one is taken.
    meet: Vec<u16>,
    secret: String,
    /// The port the person would like; another free one is taken if it is in use.
    port: u16,
}

pub fn is_link(argument: &str) -> bool {
    argument.starts_with("beaconremote://tunnel?")
        || argument.starts_with("beaconremote://tunnel/?")
}

fn link(text: &str) -> Option<Link> {
    if !is_link(text) || text.len() > 300 {
        return None;
    }
    let (mut meet, mut secret, mut port) = (Vec::new(), None, None);
    for part in text.split_once('?')?.1.split('&') {
        match part.split_once('=')? {
            ("meet", value) => {
                for one in value.split('-') {
                    meet.push(one.parse().ok().filter(|port| *port >= 1024)?);
                }
            }
            ("secret", value) => secret = Some(value.to_owned()),
            ("port", value) => port = Some(value.parse().ok()?),
            _ => return None,
        }
    }
    let secret = secret.filter(|secret| {
        secret.len() == 43
            && secret
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    })?;
    ((1..=5).contains(&meet.len())).then_some(Link {
        meet,
        secret,
        port: port?,
    })
}

/// The sites whose page may use a tunnel: the server this app was built for, and the one it is paired with.
fn sites() -> Vec<String> {
    let built_for = reqwest::Url::parse(&crate::support::server())
        .map(|url| url.origin().ascii_serialization());
    built_for
        .into_iter()
        .chain(crate::paired_origin())
        .collect()
}

pub fn run(text: &str) {
    let Some(link) = link(text) else { return };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(serve(link, sites()));
}

async fn listen(ports: impl IntoIterator<Item = u16>) -> Option<TcpListener> {
    for port in ports {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)).await {
            return Some(listener);
        }
    }
    None
}

/// Accepts only the page that made the link.
async fn greet(
    stream: TcpStream,
    secret: &str,
    sites: &[String],
) -> Option<WebSocketStream<TcpStream>> {
    // The error is the library's own type, as large as it is.
    #[allow(clippy::result_large_err)]
    let check = |request: &Request, response: Response| {
        let origin = request
            .headers()
            .get("origin")
            .and_then(|v| v.to_str().ok());
        let ours = origin.is_some_and(|origin| sites.iter().any(|site| site == origin))
            && request.uri().path() == format!("/{secret}");
        if ours {
            return Ok(response);
        }
        let mut refused = ErrorResponse::new(None);
        *refused.status_mut() = StatusCode::FORBIDDEN;
        Err(refused)
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(64 * 1024))
        .max_frame_size(Some(64 * 1024));
    let accepted = tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(config));
    tokio::time::timeout(HANDSHAKE_WAIT, accepted)
        .await
        .ok()?
        .ok()
}

async fn serve(link: Link, sites: Vec<String>) {
    let Some(meeting) = listen(link.meet).await else {
        return;
    };
    let until = Instant::now() + PAGE_WAIT;
    let page = loop {
        let Ok(Ok((stream, _))) = tokio::time::timeout_at(until, meeting.accept()).await else {
            return;
        };
        if let Some(page) = greet(stream, &link.secret, &sites).await {
            break page;
        }
    };
    // One page, once: the secret is spent.
    drop(meeting);
    let (mut to_page, mut from_page) = page.split();
    let wished = Some(link.port).filter(|port| *port >= 1024);
    let Some(listener) = listen(wished.into_iter().chain([0])).await else {
        let _ = to_page.close().await;
        return;
    };
    let Ok(address) = listener.local_addr() else {
        return;
    };
    let ready = format!(r#"{{"type":"listening","port":{}}}"#, address.port());
    if to_page.send(Message::text(ready)).await.is_err() {
        return;
    }
    let (out, mut to_send) = mpsc::channel::<Vec<u8>>(32);
    // This end is never locked: the computer's end decides.
    let (_go, going) = watch::channel(true);
    let mut connections = Connections::default();
    let mut next = 0u32;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                if connections.full() {
                    continue;
                }
                // The page keeps the highest byte for itself, to tell several tunnels apart.
                next = (next + 1) & 0x00ff_ffff;
                if connections.has(next) {
                    continue;
                }
                if to_page.send(Message::binary(frame(next, OPEN, &[]))).await.is_err() {
                    return;
                }
                let (out, going) = (out.clone(), going.clone());
                let _ = stream.set_nodelay(true);
                connections.start(next, |carried| carried.carry(stream, out, going));
            }
            message = from_page.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    let Some((id, kind, payload)) = parse(&bytes) else { continue };
                    if let Some(answer) = connections.take(id, kind, payload) {
                        if to_page.send(Message::binary(answer)).await.is_err() {
                            return;
                        }
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            Some(message) = to_send.recv() => {
                if let Some((id, CLOSE, _)) = parse(&message) {
                    connections.remove(id);
                }
                if to_page.send(Message::binary(message)).await.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    const SECRET: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNO_-";
    const SITE: &str = "https://remote.example.com";

    #[test]
    fn only_a_whole_link_is_taken() {
        let good = format!("beaconremote://tunnel?meet=40001-40002&secret={SECRET}&port=3390");
        assert_eq!(
            link(&good),
            Some(Link {
                meet: vec![40001, 40002],
                secret: SECRET.into(),
                port: 3390
            })
        );
        assert!(link(&good.replace("tunnel?", "tunnel/?")).is_some());
        for bad in [
            good.replace("tunnel", "pair"),
            good.replace("40001-40002", "80"),
            good.replace("40001-40002", "4-1-2-3-4-5"),
            good.replace(SECRET, "short"),
            good.replace("&port=3390", ""),
            format!("{good}&more=1"),
            good.replace("3390", "99999"),
        ] {
            assert_eq!(link(&bad), None, "{bad}");
        }
    }

    async fn page(
        meet: u16,
        path: &str,
        origin: Option<&str>,
    ) -> Option<WebSocketStream<TcpStream>> {
        let mut request = format!("ws://127.0.0.1:{meet}/{path}")
            .into_client_request()
            .unwrap();
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert("origin", origin.parse().unwrap());
        }
        for _ in 0..50 {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", meet)).await {
                return tokio_tungstenite::client_async(request, stream)
                    .await
                    .ok()
                    .map(|(page, _)| page);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        None
    }

    #[tokio::test]
    async fn only_the_right_page_opens_the_port_and_it_closes_with_the_page() {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let meet = free.local_addr().unwrap().port();
        drop(free);
        // The wished port is in use, so another one is taken.
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let wished = taken.local_addr().unwrap().port();
        let served = tokio::spawn(serve(
            Link {
                meet: vec![meet],
                secret: SECRET.into(),
                port: wished,
            },
            vec![SITE.into()],
        ));
        assert!(page(meet, SECRET, Some("https://evil.example"))
            .await
            .is_none());
        assert!(page(meet, SECRET, None).await.is_none());
        assert!(page(meet, "wrong", Some(SITE)).await.is_none());
        let mut page = page(meet, SECRET, Some(SITE))
            .await
            .expect("the right page");
        let said = page.next().await.unwrap().unwrap().into_text().unwrap();
        let port: u16 = said
            .strip_prefix(r#"{"type":"listening","port":"#)
            .and_then(|rest| rest.strip_suffix('}'))
            .unwrap()
            .parse()
            .unwrap();
        assert_ne!(port, wished);

        let mut program = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        program.write_all(b"question").await.unwrap();
        let open = page.next().await.unwrap().unwrap().into_data();
        assert_eq!(parse(&open), Some((1, OPEN, &[][..])));
        let data = page.next().await.unwrap().unwrap().into_data();
        assert_eq!(parse(&data), Some((1, DATA, &b"question"[..])));
        page.send(Message::binary(frame(1, DATA, b"answer")))
            .await
            .unwrap();
        page.send(Message::binary(frame(1, CLOSE, &[DONE])))
            .await
            .unwrap();
        let mut answer = [0u8; 6];
        program.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"answer");

        drop(page);
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .unwrap()
            .unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }
}
