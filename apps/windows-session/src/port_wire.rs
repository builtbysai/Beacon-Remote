//! The messages of a tunnel (ADR 0082) and the carrying of one connection, the same at both ends: the computer's session
//! and the app on the PC in front.
//!
//! Every message is binary: a connection number (u32, big endian), a kind and what belongs to it. Both ways: `DATA`,
//! `CREDIT` (u32: bytes passed on, so as many more may come), `END` (no more data this way) and `CLOSE` (a reason). Viewer
//! to computer also `OPEN` (u16 port, then the host's name), or `OPEN_RDP` for Remote Desktop in the page (ADR 0129). Computer
//! to viewer also `OPENED`.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, oneshot, watch, Semaphore},
};

pub const OPEN: u8 = 1;
pub const DATA: u8 = 2;
pub const CREDIT: u8 = 3;
pub const END: u8 = 4;
pub const CLOSE: u8 = 5;
pub const OPENED: u8 = 6;
/// Like `OPEN`, for Remote Desktop: the computer does its encryption (ADR 0129).
pub const OPEN_RDP: u8 = 7;

/// Why a connection closed; the page says it in words.
pub const DONE: u8 = 0;
pub const REFUSED: u8 = 1;
pub const LOCKED: u8 = 2;
pub const TOO_MANY: u8 = 3;

/// Bytes under way on one connection and way, at most.
pub const WINDOW: usize = 256 * 1024;
const CHUNK: usize = 16 * 1024;
pub const CONNECTIONS: usize = 32;
/// How long a program may take the rest of what came before the other end closed.
const LAST_WAIT: Duration = Duration::from_secs(60);

pub fn frame(id: u32, kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.extend_from_slice(&id.to_be_bytes());
    frame.push(kind);
    frame.extend_from_slice(payload);
    frame
}

pub fn parse(message: &[u8]) -> Option<(u32, u8, &[u8])> {
    let (id, rest) = message.split_first_chunk::<4>()?;
    let (kind, payload) = rest.split_first()?;
    Some((u32::from_be_bytes(*id), *kind, payload))
}

/// One end of a connection, for the task that carries it.
pub struct Carried {
    id: u32,
    from_peer: mpsc::UnboundedReceiver<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    credit: Arc<Semaphore>,
    gone: oneshot::Receiver<()>,
}

struct Connection {
    /// What the other end sent, for the socket; dropping it ends that way.
    to_socket: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// Bytes in `to_socket` that the socket has not taken yet.
    queued: Arc<AtomicUsize>,
    /// How much the other end will still take.
    credit: Arc<Semaphore>,
    /// Says that the other end closed: what it sent before is still passed on.
    gone: Option<oneshot::Sender<()>>,
    task: tokio::task::AbortHandle,
}
impl Drop for Connection {
    fn drop(&mut self) {
        if self.gone.is_some() {
            self.task.abort();
        }
    }
}

/// The connections of one tunnel lane.
#[derive(Default)]
pub struct Connections(HashMap<u32, Connection>);
impl Connections {
    pub fn has(&self, id: u32) -> bool {
        self.0.contains_key(&id)
    }
    pub fn full(&self) -> bool {
        self.0.len() >= CONNECTIONS
    }
    pub fn remove(&mut self, id: u32) {
        self.0.remove(&id);
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    /// Starts a connection's task. What arrives before its socket is ready waits for it.
    pub fn start<F>(&mut self, id: u32, task: impl FnOnce(Carried) -> F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let (to_socket, from_peer) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let credit = Arc::new(Semaphore::new(WINDOW));
        let (gone, is_gone) = oneshot::channel();
        let task = tokio::spawn(task(Carried {
            id,
            from_peer,
            queued: queued.clone(),
            credit: credit.clone(),
            gone: is_gone,
        }))
        .abort_handle();
        self.0.insert(
            id,
            Connection {
                to_socket: Some(to_socket),
                queued,
                credit,
                gone: Some(gone),
                task,
            },
        );
    }
    /// Takes a message for a connection that is already there, and returns the answer if it broke the rules.
    pub fn take(&mut self, id: u32, kind: u8, payload: &[u8]) -> Option<Vec<u8>> {
        let connection = self.0.get_mut(&id)?;
        match kind {
            DATA => {
                let fits = connection.queued.fetch_add(payload.len(), Ordering::AcqRel)
                    + payload.len()
                    <= WINDOW
                    && connection
                        .to_socket
                        .as_ref()
                        .is_some_and(|to| to.send(payload.to_vec()).is_ok());
                // More than was allowed, or after its own end: not a peer that keeps to the rules.
                if !fits {
                    self.0.remove(&id);
                    return Some(frame(id, CLOSE, &[DONE]));
                }
            }
            CREDIT => {
                if let Ok(bytes) = <[u8; 4]>::try_from(payload) {
                    let room = WINDOW.saturating_sub(connection.credit.available_permits());
                    connection
                        .credit
                        .add_permits((u32::from_be_bytes(bytes) as usize).min(room));
                }
            }
            END => connection.to_socket = None,
            CLOSE => {
                if let Some(gone) = self.0.remove(&id).and_then(|mut closed| closed.gone.take()) {
                    let _ = gone.send(());
                }
            }
            _ => {}
        }
        None
    }
}

impl Carried {
    pub fn id(&self) -> u32 {
        self.id
    }
    /// The first message of the other end, before anything is carried: it waits until `whole` says how long it is
    /// (`Some(Ok(length))`) or that it is not one (`Some(Err(()))`), and takes at most `most` bytes. Returns the message and
    /// whatever came after it.
    pub async fn first(
        &mut self,
        most: usize,
        out: &mpsc::Sender<Vec<u8>>,
        whole: impl Fn(&[u8]) -> Option<Result<usize, ()>>,
    ) -> Option<(Vec<u8>, Vec<u8>)> {
        let mut got = Vec::new();
        loop {
            if let Some(length) = whole(&got) {
                let length = length.ok()?;
                if length > got.len() || length > most {
                    return None;
                }
                let rest = got.split_off(length);
                return Some((got, rest));
            }
            if got.len() >= most {
                return None;
            }
            let bytes = self.from_peer.recv().await?;
            self.queued.fetch_sub(bytes.len(), Ordering::AcqRel);
            let taken = (bytes.len() as u32).to_be_bytes();
            out.send(frame(self.id, CREDIT, &taken)).await.ok()?;
            got.extend_from_slice(&bytes);
        }
    }

    /// Sends bytes to the other end as the window allows, before anything is carried.
    pub async fn tell(&self, out: &mpsc::Sender<Vec<u8>>, bytes: &[u8]) -> Option<()> {
        for part in bytes.chunks(CHUNK) {
            self.credit
                .acquire_many(part.len() as u32)
                .await
                .ok()?
                .forget();
            out.send(frame(self.id, DATA, part)).await.ok()?;
        }
        Some(())
    }

    /// Carries both ways until both have ended or one fails, then says `CLOSE`. While `go` is false nothing passes, and
    /// nothing is lost.
    pub async fn carry<S>(self, stream: S, out: mpsc::Sender<Vec<u8>>, go: watch::Receiver<bool>)
    where
        S: AsyncRead + AsyncWrite + Send + Unpin,
    {
        let Carried {
            id,
            mut from_peer,
            queued,
            credit,
            mut gone,
        } = self;
        let (mut read, mut write) = tokio::io::split(stream);
        let (mut may_read, mut may_write) = (go.clone(), go);
        let said = out.clone();
        let reading = async {
            let mut buffer = vec![0u8; CHUNK];
            loop {
                let Ok(first) = credit.acquire().await else {
                    return false;
                };
                first.forget();
                let mut allowed = 1;
                let more = credit.available_permits().min(CHUNK - 1);
                if let Ok(rest) = credit.try_acquire_many(more as u32) {
                    rest.forget();
                    allowed += more;
                }
                if may_read.wait_for(|go| *go).await.is_err() {
                    return false;
                }
                match read.read(&mut buffer[..allowed]).await {
                    Ok(0) => {
                        let _ = said.send(frame(id, END, &[])).await;
                        return true;
                    }
                    Ok(length) => {
                        credit.add_permits(allowed - length);
                        if said.send(frame(id, DATA, &buffer[..length])).await.is_err() {
                            return false;
                        }
                    }
                    Err(_) => return false,
                }
            }
        };
        let writing = async {
            while let Some(bytes) = from_peer.recv().await {
                if may_write.wait_for(|go| *go).await.is_err()
                    || write.write_all(&bytes).await.is_err()
                {
                    return false;
                }
                queued.fetch_sub(bytes.len(), Ordering::AcqRel);
                let taken = (bytes.len() as u32).to_be_bytes();
                if out.send(frame(id, CREDIT, &taken)).await.is_err() {
                    return false;
                }
            }
            write.shutdown().await.is_ok()
        };
        // A way that broke ends the other too; one that simply ended does not.
        let whole = async {
            tokio::pin!(reading, writing);
            tokio::select! {
                fine = &mut reading => fine && writing.await,
                fine = &mut writing => fine && tokio::select! {
                    fine = reading => fine,
                    _ = &mut gone => true,
                },
                Ok(()) = &mut gone => matches!(tokio::time::timeout(LAST_WAIT, writing).await, Ok(true)),
            }
        };
        whole.await;
        let _ = out.send(frame(id, CLOSE, &[DONE])).await;
    }
}
