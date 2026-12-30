//! One encoded picture for several viewers (ADR 0116). Each viewer has a process of its own on this computer. The first one
//! that encodes a display at a quality offers its encoded pictures to the others here; they take them instead of
//! capturing and encoding the same again. Everything else stays with each process: its connection and keys, its lease,
//! pause and Stop, checked before each picture as always.
//!
//! The way between them is a pipe on Windows and a socket without a file on Linux. Each side checks that the other is this
//! very program, run by the same person. Offering side: the frame rate (4 bytes) once, then for each picture its length and
//! what encoding costs (4 bytes each) and the picture. A length of 0 ends the offer and says which quality it moves to, so
//! that all can meet there. Taking side: one byte asks for a whole picture. Nothing else.
use crate::encoder::EncodedFrame;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc as blocking, Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
};

/// Pictures on the way to one taker or waiting there, at most. One that needs more is too slow for a shared picture.
const WAITING: usize = 4;
/// As many as may view one computer.
const TAKERS: usize = 8;
const LARGEST: usize = 16 * 1024 * 1024;

/// Whether decoding can begin with this picture: H.264 with its settings or a picture that stands alone.
fn is_whole(picture: &[u8]) -> bool {
    picture
        .windows(4)
        .any(|at| at[..3] == [0, 0, 1] && matches!(at[3] & 31, 5 | 7))
}

struct Picture {
    bytes: Vec<u8>,
    cost: u32,
}
type Takers = Arc<Mutex<Vec<mpsc::Sender<Arc<Picture>>>>>;

/// This process's pictures, for whoever wants the same. Ends when dropped: the others notice and go on by themselves.
pub struct Offer {
    takers: Takers,
    whole: Arc<AtomicBool>,
    end: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Offer {
    fn drop(&mut self) {
        // Unless it is still saying where it moves to.
        if self.end.is_some() {
            self.task.abort();
        }
    }
}
impl Offer {
    fn new(runtime: &tokio::runtime::Handle, fps: u32, mut door: place::Door) -> Self {
        let takers = Takers::default();
        let whole = Arc::new(AtomicBool::new(false));
        let (to, wanted) = (takers.clone(), whole.clone());
        let (end, mut ended) = tokio::sync::oneshot::channel();
        let task = runtime.spawn(async move {
            // Ends with this task, and every link with it.
            let mut links = tokio::task::JoinSet::new();
            loop {
                let taker = tokio::select! {
                    taker = door.next() => taker,
                    _ = &mut ended => break,
                };
                let Ok(taker) = taker else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                while links.try_join_next().is_some() {}
                if links.len() < TAKERS {
                    links.spawn(give(taker, fps, to.clone(), wanted.clone()));
                }
            }
            drop(door);
            let _ = tokio::time::timeout(Duration::from_secs(1), async {
                while links.join_next().await.is_some() {}
            })
            .await;
        });
        Self {
            takers,
            whole,
            end: Some(end),
            task,
        }
    }
    /// Ends the offer and tells the others the quality it moves to.
    pub fn move_to(mut self, tier: usize) {
        if let Ok(mut takers) = self.takers.lock() {
            let word = Arc::new(Picture {
                bytes: Vec::new(),
                cost: tier as u32,
            });
            for taker in takers.drain(..) {
                let _ = taker.try_send(word.clone());
            }
        }
        if let Some(end) = self.end.take() {
            let _ = end.send(());
        }
    }
    /// Hands a picture to everybody who takes it. Whoever has not kept up is left behind and encodes for itself.
    pub fn give(&self, frame: &EncodedFrame, cost: u32) {
        let Ok(mut takers) = self.takers.lock() else {
            return;
        };
        if takers.is_empty() {
            return;
        }
        let picture = Arc::new(Picture {
            bytes: frame.bytes.clone(),
            cost,
        });
        takers.retain(|taker| taker.try_send(picture.clone()).is_ok());
    }
    pub fn is_taken(&self) -> bool {
        self.takers
            .lock()
            .is_ok_and(|takers| takers.iter().any(|taker| !taker.is_closed()))
    }
    /// Whether somebody needs a whole picture. Stays until `whole_given`.
    pub fn wants_whole(&self) -> bool {
        self.whole.load(Ordering::Acquire)
    }
    pub fn whole_given(&self) {
        self.whole.store(false, Ordering::Release);
    }
}

/// One taker, until either side ends.
async fn give<S: AsyncRead + AsyncWrite + Send + 'static>(
    stream: S,
    fps: u32,
    takers: Takers,
    whole: Arc<AtomicBool>,
) {
    let (mut from, mut to) = tokio::io::split(stream);
    if to.write_all(&fps.to_le_bytes()).await.is_err() {
        return;
    }
    let (sender, mut pictures) = mpsc::channel::<Arc<Picture>>(WAITING);
    if let Ok(mut takers) = takers.lock() {
        takers.push(sender);
    }
    whole.store(true, Ordering::Release);
    let mut asked = [0u8; 1];
    loop {
        tokio::select! {
            picture = pictures.recv() => {
                let Some(picture) = picture else { return };
                let mut head = [0u8; 8];
                head[..4].copy_from_slice(&(picture.bytes.len() as u32).to_le_bytes());
                head[4..].copy_from_slice(&picture.cost.to_le_bytes());
                if to.write_all(&head).await.is_err() || to.write_all(&picture.bytes).await.is_err()
                    || to.flush().await.is_err()
                {
                    return;
                }
            }
            read = from.read(&mut asked) => match read {
                Ok(1) => whole.store(true, Ordering::Release),
                _ => return,
            },
        }
    }
}

/// The offer has ended, or this process did not keep up with it. With the quality it moved to, if it said so.
#[derive(Debug, PartialEq, Eq)]
pub struct Gone(pub Option<usize>);

/// Another process's pictures.
pub struct Taken {
    pub fps: u32,
    pictures: blocking::Receiver<Result<(EncodedFrame, u32), Gone>>,
    ask: mpsc::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Taken {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Taken {
    async fn from<S: AsyncRead + AsyncWrite + Send + 'static>(stream: S) -> Option<Self> {
        let (mut from, mut to) = tokio::io::split(stream);
        let mut fps = [0u8; 4];
        from.read_exact(&mut fps).await.ok()?;
        let fps = u32::from_le_bytes(fps);
        if !(1..=240).contains(&fps) {
            return None;
        }
        let (sender, pictures) = blocking::sync_channel(WAITING);
        let (ask, mut asked) = mpsc::channel::<()>(1);
        let task = tokio::spawn(async move {
            // Reading is never given up halfway through a picture, so asking has a task of its own.
            let mut asking = tokio::task::JoinSet::new();
            asking.spawn(async move {
                while asked.recv().await.is_some() {
                    if to.write_all(&[1]).await.is_err() || to.flush().await.is_err() {
                        return;
                    }
                }
            });
            let mut begun = false;
            loop {
                let mut head = [0u8; 8];
                if from.read_exact(&mut head).await.is_err() {
                    return;
                }
                let word = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().expect("4"));
                let length = word(0) as usize;
                if length == 0 {
                    let tier = word(4) as usize;
                    if tier < crate::adapt::TIERS.len() {
                        let _ = sender.try_send(Err(Gone(Some(tier))));
                    }
                    return;
                }
                if length > LARGEST {
                    return;
                }
                let mut bytes = vec![0; length];
                if from.read_exact(&mut bytes).await.is_err() {
                    return;
                }
                // What came before the first whole picture cannot be shown.
                begun |= is_whole(&bytes);
                let frame = EncodedFrame {
                    bytes,
                    timestamp: 0,
                };
                if begun && sender.try_send(Ok((frame, word(4)))).is_err() {
                    return;
                }
            }
        });
        Some(Self {
            fps,
            pictures,
            ask,
            task,
        })
    }
    /// The next picture and what encoding costs there, the first one always whole. None: nothing new in that time.
    pub fn next(&self, wait: Duration) -> Result<Option<(EncodedFrame, u32)>, Gone> {
        match self.pictures.recv_timeout(wait) {
            Ok(Ok(picture)) => Ok(Some(picture)),
            Ok(Err(gone)) => Err(gone),
            Err(blocking::RecvTimeoutError::Timeout) => Ok(None),
            Err(blocking::RecvTimeoutError::Disconnected) => Err(Gone(None)),
        }
    }
    pub fn ask_for_whole(&self) {
        let _ = self.ask.try_send(());
    }
}

pub enum Joined {
    Taken(Taken),
    Offered(Offer),
    /// Neither worked just now: this process encodes for itself.
    Alone,
}

/// The name of one display at one quality. It says nothing about either to who can list names.
pub fn name(display: &str, tier: crate::adapt::Tier) -> String {
    use sha2::{Digest, Sha256};
    let what = format!("{display}\n{tier:?}");
    let hash = Sha256::digest(what.as_bytes());
    let short: String = hash[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("beacon-remote-picture-{}-{short}", place::person())
}

/// Takes the pictures of `name` if somebody offers them. From a thread that may wait.
pub fn take(runtime: &tokio::runtime::Handle, name: &str) -> Option<Taken> {
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_millis(300), async {
            Taken::from(place::enter(name).await?).await
        })
        .await
        .ok()
        .flatten()
    })
}

/// Takes the pictures of `name`, or offers this process's own at `fps` if nobody does.
pub fn join(runtime: &tokio::runtime::Handle, name: &str, fps: u32) -> Joined {
    if let Some(taken) = take(runtime, name) {
        return Joined::Taken(taken);
    }
    let door = {
        let _in = runtime.enter();
        place::Door::open(name)
    };
    match door {
        Ok(door) => Joined::Offered(Offer::new(runtime, fps, door)),
        // Somebody was faster.
        Err(_) => take(runtime, name).map_or(Joined::Alone, Joined::Taken),
    }
}

/// Whether two processes run the same program file.
fn same_program(own: Option<std::path::PathBuf>, other: Option<std::path::PathBuf>) -> bool {
    own.is_some() && own == other
}

#[cfg(windows)]
mod place {
    use std::{ffi::c_void, io, os::windows::io::AsRawHandle, path::PathBuf};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        System::{
            Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };

    fn session(process: u32) -> Option<u32> {
        let mut session = 0;
        (unsafe { ProcessIdToSessionId(process, &mut session) } != 0).then_some(session)
    }
    /// The Windows session: another signed-in person has another screen.
    pub fn person() -> String {
        session(std::process::id()).map_or_else(|| "x".into(), |session| session.to_string())
    }
    fn program(process: u32) -> Option<PathBuf> {
        let open = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
        if open.is_null() {
            return None;
        }
        let mut path = vec![0u16; 1024];
        let mut length = path.len() as u32;
        let read =
            unsafe { QueryFullProcessImageNameW(open, 0, path.as_mut_ptr(), &mut length) } != 0;
        unsafe { CloseHandle(open) };
        read.then(|| PathBuf::from(String::from_utf16_lossy(&path[..length as usize])))
    }
    pub(super) fn is_own(process: u32) -> bool {
        let own = std::process::id();
        super::same_program(program(own), program(process)) && session(own) == session(process)
    }
    fn other(
        pipe: &impl AsRawHandle,
        ask: unsafe extern "system" fn(HANDLE, *mut u32) -> i32,
    ) -> Option<u32> {
        let mut process = 0;
        (unsafe { ask(pipe.as_raw_handle(), &mut process) } != 0).then_some(process)
    }
    fn full(name: &str) -> String {
        format!(r"\\.\pipe\{name}")
    }

    pub struct Door {
        name: String,
        waiting: NamedPipeServer,
    }
    impl Door {
        /// Fails if somebody else has it.
        pub fn open(name: &str) -> io::Result<Self> {
            let name = full(name);
            let waiting = serve(&name, true)?;
            Ok(Self { name, waiting })
        }
        pub async fn next(&mut self) -> io::Result<NamedPipeServer> {
            self.waiting.connect().await?;
            let next = serve(&self.name, false)?;
            let taker = std::mem::replace(&mut self.waiting, next);
            other(&taker, GetNamedPipeClientProcessId)
                .filter(|process| is_own(*process))
                .map(|_| taker)
                .ok_or_else(|| io::ErrorKind::PermissionDenied.into())
        }
    }
    /// Only the person who runs this program may open it, from this computer.
    fn serve(name: &str, first: bool) -> io::Result<NamedPipeServer> {
        let rights: Vec<u16> = "D:P(A;;GA;;;OW)".encode_utf16().chain(Some(0)).collect();
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rights.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // The descriptor lives until after the call.
        let pipe = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attributes as *mut SECURITY_ATTRIBUTES).cast::<c_void>(),
                )
        };
        unsafe { LocalFree(descriptor) };
        pipe
    }
    /// None: nobody offers it, or not this program.
    pub async fn enter(name: &str) -> Option<NamedPipeClient> {
        let pipe = ClientOptions::new().open(full(name)).ok()?;
        other(&pipe, GetNamedPipeServerProcessId)
            .filter(|process| is_own(*process))
            .map(|_| pipe)
    }
}

#[cfg(target_os = "linux")]
mod place {
    use std::{
        io,
        os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixListener as Listener, UnixStream as Stream},
        },
        path::PathBuf,
    };
    use tokio::net::{UnixListener, UnixStream};

    fn user() -> u32 {
        rustix::process::getuid().as_raw()
    }
    /// The person and their screen: names without a file are seen by everybody on this computer.
    pub fn person() -> String {
        let screen = std::env::var("DISPLAY").unwrap_or_default();
        let screen: String = screen.chars().filter(char::is_ascii_alphanumeric).collect();
        format!("{}-{screen}", user())
    }
    fn program(process: u32) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{process}/exe")).ok()
    }
    pub(super) fn is_own(process: u32) -> bool {
        super::same_program(program(std::process::id()), program(process))
    }
    fn trusted(stream: &UnixStream) -> bool {
        stream.peer_cred().is_ok_and(|other| {
            other.uid() == user()
                && other
                    .pid()
                    .and_then(|process| u32::try_from(process).ok())
                    .is_some_and(is_own)
        })
    }

    pub struct Door(UnixListener);
    impl Door {
        /// Fails if somebody else has it.
        pub fn open(name: &str) -> io::Result<Self> {
            let listener = Listener::bind_addr(&SocketAddr::from_abstract_name(name)?)?;
            listener.set_nonblocking(true)?;
            Ok(Self(UnixListener::from_std(listener)?))
        }
        pub async fn next(&mut self) -> io::Result<UnixStream> {
            let (stream, _) = self.0.accept().await?;
            if trusted(&stream) {
                Ok(stream)
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
    }
    /// None: nobody offers it, or not this program of this person.
    pub async fn enter(name: &str) -> Option<UnixStream> {
        let stream = Stream::connect_addr(&SocketAddr::from_abstract_name(name).ok()?).ok()?;
        stream.set_nonblocking(true).ok()?;
        UnixStream::from_std(stream).ok().filter(trusted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: [u8; 6] = [0, 0, 0, 1, 0x67, 1];
    const CHANGE: [u8; 6] = [0, 0, 0, 1, 0x41, 2];
    const SOON: Duration = Duration::from_secs(5);

    fn frame(bytes: &[u8]) -> EncodedFrame {
        EncodedFrame {
            bytes: bytes.to_vec(),
            timestamp: 7,
        }
    }
    fn own_name() -> String {
        format!("beacon-remote-picture-test-{}", uuid::Uuid::new_v4())
    }
    fn until(what: impl Fn() -> bool) {
        let end = std::time::Instant::now() + SOON;
        while !what() {
            assert!(std::time::Instant::now() < end, "in time");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// As in the program: the pictures come and go on a thread that may wait.
    fn on_a_thread(test: fn(tokio::runtime::Handle)) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        test(runtime.handle().clone());
    }

    #[test]
    fn others_get_the_same_bytes_from_a_whole_picture_on() {
        on_a_thread(|runtime| {
            let name = own_name();
            assert!(take(&runtime, &name).is_none(), "nobody offers it yet");
            let Joined::Offered(offer) = join(&runtime, &name, 30) else {
                panic!("the first one offers");
            };
            let takers: Vec<Taken> = (0..2)
                .map(|_| match join(&runtime, &name, 30) {
                    Joined::Taken(taken) => taken,
                    _ => panic!("the others take"),
                })
                .collect();
            until(|| offer.takers.lock().unwrap().len() == 2);
            assert!(offer.wants_whole(), "a new one needs a whole picture");
            offer.give(&frame(&CHANGE), 500);
            offer.whole_given();
            offer.give(&frame(&WHOLE), 501);
            offer.give(&frame(&CHANGE), 502);
            for taken in &takers {
                assert_eq!(taken.fps, 30);
                let (first, cost) = taken.next(SOON).unwrap().unwrap();
                assert_eq!((&first.bytes[..], cost), (&WHOLE[..], 501));
                assert_eq!(taken.next(SOON).unwrap().unwrap().0.bytes, CHANGE);
                assert!(taken.next(Duration::from_millis(20)).unwrap().is_none());
            }
            assert!(!offer.wants_whole());
            takers[1].ask_for_whole();
            until(|| offer.wants_whole());
            // One leaves; the other goes on.
            let mut takers = takers;
            takers.remove(0);
            until(|| {
                offer.give(&frame(&CHANGE), 1);
                std::thread::sleep(Duration::from_millis(20));
                takers[0].next(SOON).unwrap().unwrap();
                offer.takers.lock().unwrap().len() == 1
            });
        });
    }

    #[test]
    fn an_offer_that_ends_is_noticed_and_replaced() {
        on_a_thread(|runtime| {
            let name = own_name();
            let Joined::Offered(offer) = join(&runtime, &name, 60) else {
                panic!("offers");
            };
            let taken = take(&runtime, &name).unwrap();
            until(|| offer.is_taken());
            drop(offer);
            until(|| taken.next(Duration::from_millis(10)).is_err());
            // Its place is free as soon as it has gone.
            until(|| matches!(join(&runtime, &name, 60), Joined::Offered(_)));
        });
    }

    #[test]
    fn an_offer_that_moves_says_where_after_its_last_picture() {
        on_a_thread(|runtime| {
            let name = own_name();
            let Joined::Offered(offer) = join(&runtime, &name, 60) else {
                panic!("offers");
            };
            let taken = take(&runtime, &name).unwrap();
            until(|| offer.is_taken());
            offer.give(&frame(&WHOLE), 1);
            offer.move_to(3);
            assert_eq!(taken.next(SOON).unwrap().unwrap().0.bytes, WHOLE);
            assert_eq!(taken.next(SOON).err(), Some(Gone(Some(3))));
            until(|| matches!(join(&runtime, &name, 60), Joined::Offered(_)));
        });
    }

    #[test]
    fn one_that_does_not_keep_up_is_left_behind_and_holds_nobody_back() {
        on_a_thread(|runtime| {
            let name = own_name();
            let Joined::Offered(offer) = join(&runtime, &name, 60) else {
                panic!("offers");
            };
            let slow = take(&runtime, &name).unwrap();
            until(|| offer.is_taken());
            let large = [&WHOLE[..], &vec![9; 300_000]].concat();
            let started = std::time::Instant::now();
            until(|| {
                offer.give(&frame(&large), 1);
                !offer.is_taken()
            });
            assert!(started.elapsed() < SOON);
            // What it had is still in order; then it learns that it is alone.
            until(|| slow.next(Duration::from_millis(10)).is_err());
        });
    }

    #[test]
    fn a_whole_picture_is_known_by_its_settings_or_itself() {
        assert!(is_whole(&WHOLE));
        assert!(is_whole(&[0, 0, 1, 0x65, 0]));
        assert!(!is_whole(&CHANGE));
        assert!(!is_whole(&[]));
    }

    #[test]
    fn only_this_program_is_the_other_side() {
        assert!(place::is_own(std::process::id()));
        #[cfg(windows)]
        let (program, wait) = ("ping.exe", ["-n", "20", "127.0.0.1"]);
        #[cfg(target_os = "linux")]
        let (program, wait) = ("tail", ["-n", "0", "-f"]);
        let mut stranger = std::process::Command::new(program)
            .args(wait)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let own = place::is_own(stranger.id());
        let _ = stranger.kill();
        let _ = stranger.wait();
        assert!(!own);
        assert!(!same_program(None, None), "unknown is not the same");
        let tier = crate::adapt::TIERS[1];
        assert_ne!(name("one", tier), name("two", tier));
        assert_ne!(name("one", tier), name("one", crate::adapt::TIERS[2]));
    }
}
