//! Remote Desktop to another device in the computer's network, in the owner's page (ADR 0129). A page cannot do the
//! encryption that Remote Desktop begins with, so this computer does it, as the "RDCleanPath" of IronRDP's web client
//! describes: the page sends its first X.224 message here with the device it means, this side passes it on, does the TLS
//! handshake with the device and answers with the device's reply and its certificates. From then on the page's bytes go
//! through this TLS connection. The page checks the certificate with the owner and proves the owner's sign-in to the
//! device itself (Network Level Authentication): no password ever passes here in the clear, and nothing is kept or logged.

use crate::port_wire::{frame, Carried, CLOSE, DONE};
use ironrdp_rdcleanpath::{DetectionResult, RDCleanPath, RDCleanPathPdu};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{mpsc, watch},
};

/// The page's first message is a few hundred bytes.
const MOST_FIRST: usize = 16 * 1024;
/// An X.224 message before TLS is smaller still.
const MOST_X224: usize = 1024;
const WAIT: Duration = Duration::from_secs(20);

/// How the page names a device: `host:port`, with an IPv6 address in brackets.
pub fn destination(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// What went wrong, as the page is told.
#[derive(Debug, PartialEq, Eq)]
enum Failed {
    /// Not the page's first message, or for another device than this connection.
    Request,
    /// The device does not speak Remote Desktop, or went away.
    Device,
    /// The device refused what the page offered: its own reply goes back.
    Negotiation(Vec<u8>),
    Tls,
}

/// Serves one Remote Desktop connection through the tunnel, then says `CLOSE`.
pub async fn clean_path(
    mut carried: Carried,
    device: TcpStream,
    to: (String, u16),
    out: mpsc::Sender<Vec<u8>>,
    mut go: watch::Receiver<bool>,
) {
    let id = carried.id();
    if go.wait_for(|go| *go).await.is_err() {
        return;
    }
    let started = tokio::time::timeout(WAIT, start(&mut carried, device, &to, &out)).await;
    match started {
        Ok(Ok((tls, answer, rest))) => {
            if carried.tell(&out, &answer).await.is_none() {
                return;
            }
            let mut tls = tls;
            if !rest.is_empty() && tls.write_all(&rest).await.is_err() {
                let _ = out.send(frame(id, CLOSE, &[DONE])).await;
                return;
            }
            carried.carry(tls, out, go).await;
        }
        failed => {
            let failed = failed
                .unwrap_or(Err(Failed::Device))
                .err()
                .unwrap_or(Failed::Device);
            let pdu = match failed {
                Failed::Negotiation(reply) => RDCleanPathPdu::new_negotiation_error(reply).ok(),
                Failed::Tls => Some(RDCleanPathPdu::new_tls_error(40)),
                Failed::Request | Failed::Device => Some(RDCleanPathPdu::new_general_error()),
            };
            if let Some(bytes) = pdu.and_then(|pdu| pdu.to_der().ok()) {
                let _ = carried.tell(&out, &bytes).await;
            }
            let _ = out.send(frame(id, CLOSE, &[DONE])).await;
        }
    }
}

type Tls = tokio_rustls::client::TlsStream<TcpStream>;

async fn start(
    carried: &mut Carried,
    mut device: TcpStream,
    to: &(String, u16),
    out: &mpsc::Sender<Vec<u8>>,
) -> Result<(Tls, Vec<u8>, Vec<u8>), Failed> {
    let (request, rest) = carried
        .first(MOST_FIRST, out, |bytes| {
            match RDCleanPathPdu::detect(bytes) {
                DetectionResult::Detected { total_length, .. } => Some(Ok(total_length)),
                DetectionResult::NotEnoughBytes => None,
                DetectionResult::Failed => Some(Err(())),
            }
        })
        .await
        .ok_or(Failed::Request)?;
    let pdu = RDCleanPathPdu::from_der(&request).map_err(|_| Failed::Request)?;
    let RDCleanPath::Request {
        destination: named,
        preconnection_blob,
        x224_connection_request,
        ..
    } = pdu.into_enum().map_err(|_| Failed::Request)?
    else {
        return Err(Failed::Request);
    };
    // Only the device this connection was opened for; a blob for a virtual machine's host is not served.
    if named != destination(&to.0, to.1) || preconnection_blob.is_some() {
        return Err(Failed::Request);
    }
    let asked = x224_connection_request.as_bytes();
    if tpkt_length(asked) != Some(asked.len()) {
        return Err(Failed::Request);
    }
    device.write_all(asked).await.map_err(|_| Failed::Device)?;
    let reply = read_tpkt(&mut device).await.ok_or(Failed::Device)?;
    if !offers_tls(&reply) {
        return Err(Failed::Negotiation(reply));
    }
    let address = device.peer_addr().map_err(|_| Failed::Device)?;
    let name =
        ServerName::try_from(to.0.clone()).unwrap_or_else(|_| ServerName::from(address.ip()));
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config()))
        .connect(name, device)
        .await
        .map_err(|_| Failed::Tls)?;
    let chain: Vec<Vec<u8>> = tls
        .get_ref()
        .1
        .peer_certificates()
        .unwrap_or_default()
        .iter()
        .map(|certificate| certificate.to_vec())
        .collect();
    if chain.is_empty() {
        return Err(Failed::Tls);
    }
    let answer = RDCleanPathPdu::new_response(address.to_string(), reply, chain)
        .and_then(|pdu| pdu.to_der())
        .map_err(|_| Failed::Device)?;
    Ok((tls, answer, rest))
}

/// The length a TPKT header says its message has, if these bytes begin one.
fn tpkt_length(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [3, 0, high, low, ..] => {
            let length = usize::from(u16::from_be_bytes([*high, *low]));
            (7..=MOST_X224).contains(&length).then_some(length)
        }
        _ => None,
    }
}

async fn read_tpkt(device: &mut TcpStream) -> Option<Vec<u8>> {
    let mut header = [0u8; 4];
    device.read_exact(&mut header).await.ok()?;
    let length = tpkt_length(&header)?;
    let mut message = header.to_vec();
    message.resize(length, 0);
    device.read_exact(&mut message[4..]).await.ok()?;
    Some(message)
}

/// Whether the device's X.224 reply chose TLS or Network Level Authentication: its negotiation answer with any protocol
/// but the old one without TLS, which a page must never be given.
fn offers_tls(reply: &[u8]) -> bool {
    const NEGOTIATION_RESPONSE: u8 = 2;
    // TPKT (4), X.224 connection confirm (7), then type, flags, length (2) and the protocol chosen (4).
    match reply.get(11..19) {
        Some([kind, _, 8, 0, a, b, c, d]) => {
            *kind == NEGOTIATION_RESPONSE && u32::from_le_bytes([*a, *b, *c, *d]) != 0
        }
        _ => false,
    }
}

/// TLS that takes the device's certificate as it is: a device in a home has no publicly trusted one. The page shows it to
/// the owner, who says whether it is the right device, and Network Level Authentication binds the sign-in to it.
fn config() -> rustls::ClientConfig {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring offers the default versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AsItIs(provider)))
        .with_no_client_auth()
}

#[derive(Debug)]
struct AsItIs(Arc<CryptoProvider>);

impl ServerCertVerifier for AsItIs {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    // The handshake itself is still checked: the device holds the key of the certificate it showed.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            certificate,
            signed,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            certificate,
            signed,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port_wire::{parse, Connections, DATA};
    use tokio::net::TcpListener;

    /// What a Windows computer answers when it takes Network Level Authentication.
    const CONFIRM: [u8; 19] = [
        3, 0, 0, 19, 14, 0xD0, 0, 0, 0x12, 0x34, 0, 2, 0, 8, 0, 2, 0, 0, 0,
    ];
    const REFUSE: [u8; 19] = [
        3, 0, 0, 19, 14, 0xD0, 0, 0, 0x12, 0x34, 0, 3, 0, 8, 0, 5, 0, 0, 0,
    ];
    const REQUEST: [u8; 19] = [
        3, 0, 0, 19, 14, 0xE0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 0x0B, 0, 0, 0,
    ];

    /// A device that answers the X.224 message with `reply`, then TLS with its own certificate, then says back what it gets.
    async fn device(reply: [u8; 19]) -> (u16, Vec<u8>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let made = rcgen::generate_simple_self_signed(vec!["desk.test".to_owned()]).unwrap();
        let certificate = made.cert.der().to_vec();
        let key =
            rustls::pki_types::PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(certificate.clone())], key)
        .unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut asked = [0u8; 19];
            socket.read_exact(&mut asked).await.unwrap();
            assert_eq!(asked, REQUEST);
            socket.write_all(&reply).await.unwrap();
            let Ok(mut tls) = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                .accept(socket)
                .await
            else {
                return;
            };
            let mut buffer = [0u8; 64];
            while let Ok(length @ 1..) = tls.read(&mut buffer).await {
                tls.write_all(&buffer[..length]).await.unwrap();
            }
        });
        (port, certificate)
    }

    /// One connection through the tunnel, as the page drives it: what it sends, and what comes back in order.
    struct Page {
        connections: Connections,
        from_computer: mpsc::Receiver<Vec<u8>>,
    }
    impl Page {
        async fn open(port: u16) -> Self {
            let (out, from_computer) = mpsc::channel(64);
            let (_go, going) = watch::channel(true);
            let mut connections = Connections::default();
            let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            connections.start(1, move |carried| async move {
                let _go = _go;
                clean_path(carried, stream, ("127.0.0.1".to_owned(), port), out, going).await
            });
            Page {
                connections,
                from_computer,
            }
        }
        fn send(&mut self, bytes: &[u8]) {
            assert_eq!(self.connections.take(1, DATA, bytes), None);
        }
        /// The next data, or None once it closed.
        async fn next(&mut self) -> Option<Vec<u8>> {
            loop {
                let message = self.from_computer.recv().await?;
                match parse(&message).unwrap() {
                    (1, DATA, payload) => return Some(payload.to_vec()),
                    (1, CLOSE, _) => return None,
                    _ => {}
                }
            }
        }
        async fn answer(&mut self) -> RDCleanPathPdu {
            let mut got = Vec::new();
            loop {
                if let DetectionResult::Detected { total_length, .. } = RDCleanPathPdu::detect(&got)
                {
                    if got.len() >= total_length {
                        return RDCleanPathPdu::from_der(&got[..total_length]).unwrap();
                    }
                }
                got.extend(self.next().await.expect("an answer"));
            }
        }
    }

    fn request(to: &str) -> Vec<u8> {
        RDCleanPathPdu::new_request(REQUEST.to_vec(), to.to_owned(), "beacon".to_owned(), None)
            .unwrap()
            .to_der()
            .unwrap()
    }

    #[tokio::test]
    async fn the_device_answers_through_tls_and_its_certificate_reaches_the_page() {
        let (port, certificate) = device(CONFIRM).await;
        let mut page = Page::open(port).await;
        // The page's first message may come in pieces.
        let asked = request(&destination("127.0.0.1", port));
        let (first, second) = asked.split_at(5);
        page.send(first);
        page.send(second);
        let RDCleanPath::Response {
            x224_connection_response,
            server_cert_chain,
            server_addr,
        } = page.answer().await.into_enum().unwrap()
        else {
            panic!("not an answer");
        };
        assert_eq!(x224_connection_response.as_bytes(), CONFIRM);
        assert_eq!(server_cert_chain[0].as_bytes(), certificate);
        assert_eq!(server_addr, format!("127.0.0.1:{port}"));
        page.send(b"after tls");
        assert_eq!(page.next().await.unwrap(), b"after tls");
    }

    #[tokio::test]
    async fn another_device_or_no_tls_is_refused_before_anything_passes() {
        let (port, _) = device(CONFIRM).await;
        let mut page = Page::open(port).await;
        page.send(&request("elsewhere.test:3389"));
        let answer = page.answer().await;
        assert!(answer.error.is_some());
        assert_eq!(page.next().await, None);

        let (port, _) = device(REFUSE).await;
        let mut page = Page::open(port).await;
        page.send(&request(&destination("127.0.0.1", port)));
        match page.answer().await.into_enum().unwrap() {
            RDCleanPath::NegotiationErr {
                x224_connection_response,
            } => assert_eq!(x224_connection_response, REFUSE),
            other => panic!("{other:?}"),
        }
        assert_eq!(page.next().await, None);
    }

    #[test]
    fn only_tls_or_network_level_authentication_is_taken() {
        assert!(offers_tls(&CONFIRM));
        assert!(!offers_tls(&REFUSE));
        let mut plain = CONFIRM;
        plain[15] = 0;
        assert!(!offers_tls(&plain));
        assert!(!offers_tls(&CONFIRM[..11]));
        assert_eq!(destination("::1", 3389), "[::1]:3389");
        assert_eq!(tpkt_length(&REQUEST), Some(19));
        assert_eq!(tpkt_length(&[3, 0, 0x10, 0]), None);
    }
}
