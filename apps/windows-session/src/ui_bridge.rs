//! The helper's side of ADR 0059. The helper draws nothing: it tells the host window what needs a decision and what
//! is being shared, over its stdout (one JSON line each, [`crate::ui_protocol`]), and acts only on what comes back on
//! its stdin. Everything the old consent and Stop windows enforced is enforced here, in the helper:
//!
//! * nothing is approved without an `answer` for the one pending prompt id, `allow` true, before the deadline, while
//!   the request is still pending and the input desktop is the captured one;
//! * decline is the default: no host, an expired deadline, a withdrawn request, a forged or duplicate answer, a
//!   malformed line or a closed pipe all decline or end the session;
//! * a liveness lease: if the host has not said `alive` for [`LEASE_SECONDS`] the session ends, so a hung host window
//!   cannot leave a screen shared with nobody able to press Stop.
use beacon_remote_session::ui_protocol::{
    self as wire, Prompt, PromptKind, SessionState, ToHelper, ToHost, LEASE_SECONDS, MAX_LINE,
};
use std::{
    io::{BufRead, Read, Write},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// What the person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Declined,
    View,
    Control,
}

/// What the person chose: the access level and the optional extras.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub decision: Decision,
    pub files: bool,
    pub recording: bool,
    /// The helper may hear what this computer is playing (ADR 0044). Never includes a microphone.
    pub audio: bool,
}
impl Access {
    const DECLINED: Self = Self {
        decision: Decision::Declined,
        files: false,
        recording: false,
        audio: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePermission {
    Control,
    Files,
    Recording,
    Drive,
    Print,
    Clipboard,
    UiTree,
}
impl LivePermission {
    fn detail(self) -> &'static str {
        match self {
            Self::Control => "Use the mouse and keyboard",
            Self::Files => "Send and receive files",
            Self::Recording => "Record this session",
            Self::Drive => "Open a folder you choose",
            Self::Print => "Print on a printer you choose",
            Self::Clipboard => "Set this computer's clipboard",
            Self::UiTree => "Read names of buttons and fields, never what is typed",
        }
    }
}

/// The first request: what was asked for.
#[derive(Clone)]
pub struct FirstRequest {
    pub control: bool,
    pub unlimited: bool,
    pub display: String,
    /// Extras the owner does not let this person use; the window does not offer them.
    pub withheld: Vec<String>,
    /// An Allow counts for this browser from then on (ADR 0112), and the card says so.
    pub remember: bool,
}

struct Answer {
    allow: bool,
    control: bool,
    files: bool,
    recording: bool,
    audio: bool,
    folder: Option<std::path::PathBuf>,
}
struct Pending {
    id: u32,
    answer: Option<Answer>,
}

/// What the session shows, shared with the bridge's own threads.
struct Shared {
    active: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    control: Arc<AtomicBool>,
    extras: Arc<AtomicU8>,
    desktop: bool,
    controller: String,
    session: String,
    audio: AtomicBool,
    deadline: Mutex<Option<Instant>>,
    /// The first approval is done (or not needed): the host may show the sharing card.
    shown: AtomicBool,
}
impl Shared {
    fn deadline(&self) -> Option<Instant> {
        self.deadline.lock().ok().and_then(|end| *end)
    }
}

/// The conversation with the host window.
pub struct Link {
    out: Mutex<Option<Box<dyn Write + Send>>>,
    next_id: AtomicU32,
    pending: Mutex<Option<Pending>>,
    /// Questions about copies the app has not answered yet.
    copies: Mutex<Vec<(u32, tokio::sync::oneshot::Sender<serde_json::Value>)>>,
    /// Questions about a terminal running alone the app has not answered yet.
    terminals: Mutex<Vec<(u32, tokio::sync::oneshot::Sender<Option<bool>>)>>,
    changed: Condvar,
    last_alive: Mutex<Instant>,
    /// Stops the whole helper when cleared.
    active: Arc<AtomicBool>,
    session: Mutex<Option<Arc<Shared>>>,
    /// Whether the input-desktop check applies (always, except in tests).
    check_desktop: bool,
}

static LINK: OnceLock<Arc<Link>> = OnceLock::new();

/// Tells the host that the browser which was just allowed proved its key (ADR 0112).
pub fn report_known(control: bool) {
    if let Some(link) = LINK.get() {
        link.send(&ToHost::Known { control });
    }
}

/// Asks the app about copies to other computers. It keeps the orders and holds the computer's key.
pub async fn copies(ask: wire::CopyAsk) -> Option<serde_json::Value> {
    let link = LINK.get()?;
    let id = link.next_id.fetch_add(1, Ordering::AcqRel);
    let (tell, told) = tokio::sync::oneshot::channel();
    link.copies.lock().ok()?.push((id, tell));
    link.send(&ToHost::Copies { id, ask });
    let answer = tokio::time::timeout(Duration::from_secs(5), told).await;
    if let Ok(mut waiting) = link.copies.lock() {
        waiting.retain(|(asked, _)| *asked != id);
    }
    answer.ok()?.ok()
}

/// The owner pressed Stop on the computer for the terminal that runs alone (ADR 0080, item 9).
static TERMINAL_STOP: AtomicBool = AtomicBool::new(false);

/// Whether Stop was pressed since the last look; looking clears it.
#[cfg(windows)]
pub fn take_terminal_stop() -> bool {
    TERMINAL_STOP.swap(false, Ordering::AcqRel)
}

/// Asks the app, which asks the server, whether a terminal running alone may go on. None when nobody could say.
#[cfg(windows)]
pub async fn terminal_alone(lease: &str, until_ms: u64) -> Option<bool> {
    let link = LINK.get()?;
    let id = link.next_id.fetch_add(1, Ordering::AcqRel);
    let (tell, told) = tokio::sync::oneshot::channel();
    link.terminals.lock().ok()?.push((id, tell));
    link.send(&ToHost::TerminalAlone {
        id,
        lease: lease.to_owned(),
        until_ms,
    });
    let answer = tokio::time::timeout(Duration::from_secs(25), told).await;
    if let Ok(mut waiting) = link.terminals.lock() {
        waiting.retain(|(asked, _)| *asked != id);
    }
    answer.ok()?.ok()?
}

/// Tells the app how a terminal that ran alone ended, for the owner's alerts.
#[cfg(windows)]
pub fn terminal_ended(lease: &str, ending: beacon_remote_session::terminal_linger::Ending) {
    if let Some(link) = LINK.get() {
        link.send(&ToHost::TerminalEnded {
            lease: lease.to_owned(),
            how: ending.into(),
            code: ending.code(),
        });
    }
}

impl Link {
    fn new(
        out: Option<Box<dyn Write + Send>>,
        active: Arc<AtomicBool>,
        check_desktop: bool,
    ) -> Self {
        Self {
            out: Mutex::new(out),
            next_id: AtomicU32::new(1),
            pending: Mutex::new(None),
            copies: Mutex::new(Vec::new()),
            terminals: Mutex::new(Vec::new()),
            changed: Condvar::new(),
            last_alive: Mutex::new(Instant::now()),
            active,
            session: Mutex::new(None),
            check_desktop,
        }
    }
    fn hosted(&self) -> bool {
        self.out.lock().map(|out| out.is_some()).unwrap_or(false)
    }
    fn send(&self, message: &ToHost) {
        if let Ok(mut out) = self.out.lock() {
            if let Some(writer) = out.as_mut() {
                let _ = writer
                    .write_all(wire::encode(message).as_bytes())
                    .and_then(|()| writer.flush());
            }
        }
    }
    fn desktop_ok(&self) -> bool {
        !self.check_desktop || crate::capture::desktop_receives_input()
    }
    /// The person's own desktop, or a Windows prompt over it (ADR 0096): sharing and open questions wait for them.
    fn desktop_theirs(&self) -> bool {
        self.desktop_ok() || crate::pause::at_prompt()
    }

    /// Fail closed: the host is gone, or said something this helper does not accept.
    fn stop(&self) {
        self.active.store(false, Ordering::Release);
        self.changed.notify_all();
    }

    /// True once the host has been silent for longer than the lease. Ends the helper.
    fn check_lease(&self, now: Instant) -> bool {
        let silent = self
            .last_alive
            .lock()
            .map(|seen| now.saturating_duration_since(*seen))
            .unwrap_or(Duration::MAX);
        let expired = silent > Duration::from_secs(LEASE_SECONDS);
        if expired {
            self.stop();
        }
        expired
    }

    /// One line from the host.
    fn handle(&self, line: &str) {
        let Ok(message) = wire::parse_to_helper(line) else {
            self.stop();
            return;
        };
        match message {
            ToHelper::Alive => {
                if let Ok(mut seen) = self.last_alive.lock() {
                    *seen = Instant::now();
                }
            }
            ToHelper::Stop => self.stop(),
            ToHelper::Copies { id, answer } => {
                if let Ok(mut waiting) = self.copies.lock() {
                    if let Some(at) = waiting.iter().position(|(asked, _)| *asked == id) {
                        let _ = waiting.swap_remove(at).1.send(answer);
                    }
                }
            }
            ToHelper::TerminalAlone { id, go_on } => {
                if let Ok(mut waiting) = self.terminals.lock() {
                    if let Some(at) = waiting.iter().position(|(asked, _)| *asked == id) {
                        let _ = waiting.swap_remove(at).1.send(go_on);
                    }
                }
            }
            ToHelper::TerminalStop => TERMINAL_STOP.store(true, Ordering::Release),
            ToHelper::Pause { on } => crate::pause::set(on),
            ToHelper::Mute { on } => crate::audio::set_muted(on),
            ToHelper::RevokeExtras => {
                if let Some(shared) = self.session.lock().ok().and_then(|s| s.clone()) {
                    // Everything that was allowed besides seeing and control, whatever it was.
                    shared.extras.store(0, Ordering::Release);
                }
            }
            ToHelper::SendFile { path } => {
                let shared = self.session.lock().ok().and_then(|s| s.clone());
                let allowed = shared.is_some_and(|shared| {
                    shared.active.load(Ordering::Acquire)
                        && shared.connected.load(Ordering::Acquire)
                        && crate::files_transport::Permissions::read(&shared.extras).files
                        && !crate::pause::is_paused()
                });
                if allowed {
                    crate::files::request_send(path.into());
                }
            }
            ToHelper::Answer {
                id,
                allow,
                control,
                files,
                recording,
                audio,
                folder,
            } => {
                if let Ok(mut pending) = self.pending.lock() {
                    // Only the one pending prompt, and only its first answer, counts.
                    if let Some(prompt) = pending
                        .as_mut()
                        .filter(|p| p.id == id && p.answer.is_none())
                    {
                        prompt.answer = Some(Answer {
                            allow,
                            control,
                            files,
                            recording,
                            audio,
                            folder,
                        });
                        self.changed.notify_all();
                    }
                }
            }
        }
    }

    /// Reads the host's lines until EOF or a line this helper refuses; either ends the session.
    fn read_lines(&self, mut reader: impl BufRead) {
        loop {
            let mut line = String::new();
            let read = Read::take(&mut reader, MAX_LINE as u64 + 2).read_line(&mut line);
            if !matches!(read, Ok(count) if count > 0) || !line.ends_with('\n') {
                self.stop();
                return;
            }
            self.handle(&line);
            if !self.active.load(Ordering::Acquire) {
                return;
            }
        }
    }

    /// Asks the host's person one question. Anything but an explicit allow, in time, while still pending, is `None`.
    fn ask(&self, mut prompt: Prompt, pending: &AtomicBool, deadline: Instant) -> Option<Answer> {
        if !self.hosted() || !self.active.load(Ordering::Acquire) || !self.desktop_theirs() {
            return None;
        }
        let id = {
            let mut slot = self.pending.lock().ok()?;
            if slot.is_some() {
                return None;
            }
            let id = self.next_id.fetch_add(1, Ordering::AcqRel);
            *slot = Some(Pending { id, answer: None });
            id
        };
        prompt.id = id;
        prompt.deadline_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(120_000) as u64;
        self.send(&ToHost::Prompt(prompt));
        let mut slot = self.pending.lock().ok()?;
        let answer = loop {
            if let Some(answer) = slot.as_mut().and_then(|p| p.answer.take()) {
                break Some(answer);
            }
            if !pending.load(Ordering::Acquire)
                || !self.active.load(Ordering::Acquire)
                || Instant::now() >= deadline
                || !self.desktop_theirs()
            {
                break None;
            }
            slot = self
                .changed
                .wait_timeout(slot, Duration::from_millis(25))
                .ok()?
                .0;
        };
        *slot = None;
        drop(slot);
        let answer = answer.filter(|answer| {
            answer.allow
                && pending.load(Ordering::Acquire)
                && self.active.load(Ordering::Acquire)
                && Instant::now() < deadline
                && self.desktop_ok()
        });
        if answer.is_none() {
            self.send(&ToHost::Withdraw { id });
        }
        answer
    }

    fn snapshot(&self, shared: &Shared) -> SessionState {
        let extras = crate::files_transport::Permissions::read(&shared.extras);
        SessionState {
            controller: shared.controller.clone(),
            session: shared.session.clone(),
            desktop: shared.desktop,
            connected: shared.connected.load(Ordering::Acquire),
            control: shared.control.load(Ordering::Acquire),
            driving: crate::driver::is_driving(),
            files: extras.files,
            recording: extras.recording,
            audio: shared.audio.load(Ordering::Acquire),
            paused: crate::pause::is_paused(),
            muted: crate::audio::muted(),
            more: crate::files_transport::other_extras(shared.extras.load(Ordering::Acquire)),
            recording_active: crate::files::recording(),
            note: wire::clean(&crate::files::note(), 160),
            received: crate::files::RECEIVED_COUNT.load(Ordering::Acquire),
            sent: crate::files::SENT_COUNT.load(Ordering::Acquire),
            remaining_ms: shared
                .deadline()
                .map(|end| end.saturating_duration_since(Instant::now()).as_millis() as u64),
        }
    }
}

/// Connects this helper to the host: stdout becomes the protocol pipe (ordinary prints move to stderr so nothing else
/// can reach it), stdin's remaining lines are the host's messages, and a watchdog enforces the liveness lease.
pub fn connect_host(
    reader: impl BufRead + Send + 'static,
    active: Arc<AtomicBool>,
) -> Result<(), Error> {
    let out = take_stdout()?;
    let link = Arc::new(Link::new(Some(Box::new(out)), active, true));
    LINK.set(link.clone())
        .map_err(|_| "Host link already set")?;
    let lines = link.clone();
    thread::spawn(move || lines.read_lines(reader));
    let watchdog = link;
    thread::spawn(move || {
        while watchdog.active.load(Ordering::Acquire) {
            if watchdog.check_lease(Instant::now()) {
                eprintln!("The host window stopped answering; ending the session.");
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
    Ok(())
}

/// The standalone path has no host window: requests decline and there is no Stop control to share behind.
pub fn connect_none(active: Arc<AtomicBool>) {
    let _ = LINK.set(Arc::new(Link::new(None, active, true)));
}

fn link() -> Option<Arc<Link>> {
    LINK.get().cloned()
}

#[cfg(windows)]
fn take_stdout() -> Result<std::fs::File, Error> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out as isize == -1 {
            return Err("No host pipe on stdout".into());
        }
        let mut own = std::ptr::null_mut();
        if DuplicateHandle(
            GetCurrentProcess(),
            out,
            GetCurrentProcess(),
            &mut own,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        // From here `println!` goes where stderr goes.
        SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
        Ok(std::fs::File::from_raw_handle(own))
    }
}

#[cfg(target_os = "linux")]
fn take_stdout() -> Result<std::fs::File, Error> {
    let own = rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdout(), 3)?;
    // From here `println!` goes where stderr goes.
    rustix::stdio::dup2_stdout(rustix::stdio::stderr())?;
    Ok(own.into())
}

/// The local sharing state for the host window: updated twice a second, and the one place that ends a session whose
/// deadline passed or whose desktop is no longer the one receiving input.
pub struct Session {
    shared: Arc<Shared>,
    link: Arc<Link>,
    thread: Option<thread::JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub fn start_for_approval(
        active: Arc<AtomicBool>,
        connected: Arc<AtomicBool>,
        desktop: bool,
        controller: String,
        deadline: Instant,
        control: Arc<AtomicBool>,
        extras: Arc<AtomicU8>,
        session: String,
        _first: FirstRequest,
    ) -> Result<Self, Error> {
        let session = Self::open(
            active,
            connected,
            desktop,
            controller,
            Some(deadline),
            control,
            extras,
            false,
            session,
        )?;
        Ok(session)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_access(
        active: Arc<AtomicBool>,
        connected: Arc<AtomicBool>,
        desktop: bool,
        controller: String,
        deadline: Option<Instant>,
        control: Arc<AtomicBool>,
        extras: Arc<AtomicU8>,
        audio: bool,
        session: String,
    ) -> Result<Self, Error> {
        let session = Self::open(
            active, connected, desktop, controller, deadline, control, extras, audio, session,
        )?;
        session.shared.shown.store(true, Ordering::Release);
        Ok(session)
    }

    #[allow(clippy::too_many_arguments)]
    fn open(
        active: Arc<AtomicBool>,
        connected: Arc<AtomicBool>,
        desktop: bool,
        controller: String,
        deadline: Option<Instant>,
        control: Arc<AtomicBool>,
        extras: Arc<AtomicU8>,
        audio: bool,
        session: String,
    ) -> Result<Self, Error> {
        // Refuse to share when no visible Stop can exist: no host window, or not the desktop receiving input.
        let refuse = |why: &str| -> Result<Self, Error> {
            active.store(false, Ordering::Release);
            Err(why.to_owned().into())
        };
        let Some(link) = link().filter(|link| link.hosted()) else {
            return refuse("No host window to show the sharing card and Stop");
        };
        if desktop && !link.desktop_theirs() {
            return refuse("The input desktop is not the one being shared");
        }
        let shared = Arc::new(Shared {
            active,
            connected,
            control,
            extras,
            desktop,
            controller,
            session,
            audio: AtomicBool::new(audio),
            deadline: Mutex::new(deadline),
            shown: AtomicBool::new(false),
        });
        if let Ok(mut slot) = link.session.lock() {
            *slot = Some(shared.clone());
        }
        let stopping = Arc::new(AtomicBool::new(false));
        let (watch, watch_link, watch_stop) = (shared.clone(), link.clone(), stopping.clone());
        let thread = thread::spawn(move || {
            let mut last: Option<SessionState> = None;
            let mut sent = Instant::now() - Duration::from_secs(1);
            while !watch_stop.load(Ordering::Acquire) {
                let live = watch.active.load(Ordering::Acquire)
                    && watch.deadline().is_none_or(|end| Instant::now() < end)
                    && (!watch.desktop || watch_link.desktop_theirs());
                if !live {
                    // Say why: a session that ends with no other message is hard to diagnose.
                    let still_active = watch.active.load(Ordering::Acquire);
                    if still_active {
                        let past_deadline =
                            watch.deadline().is_some_and(|end| Instant::now() >= end);
                        eprintln!(
                            "Sharing ended: {}.",
                            if past_deadline {
                                "the approved time ran out"
                            } else {
                                "the input desktop is no longer the shared one"
                            }
                        );
                    }
                    watch.active.store(false, Ordering::Release);
                    watch_link.changed.notify_all();
                    return;
                }
                if watch.shown.load(Ordering::Acquire) {
                    let state = watch_link.snapshot(&watch);
                    let same = last.as_ref().is_some_and(|old| {
                        SessionState {
                            remaining_ms: None,
                            ..old.clone()
                        } == SessionState {
                            remaining_ms: None,
                            ..state.clone()
                        }
                    });
                    if !same || sent.elapsed() >= Duration::from_millis(500) {
                        watch_link.send(&ToHost::State(state.clone()));
                        last = Some(state);
                        sent = Instant::now();
                    }
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        Ok(Self {
            shared,
            link,
            thread: Some(thread),
            stopping,
        })
    }

    /// Asks the person for the first approval (and the optional extras) through the host window.
    pub fn card(&self) -> Asker {
        Asker {
            shared: self.shared.clone(),
            link: self.link.clone(),
        }
    }
    pub fn set_deadline(&self, deadline: Option<Instant>) {
        if let Ok(mut end) = self.shared.deadline.lock() {
            *end = deadline;
        }
    }
    pub fn set_audio(&self, audio: bool) {
        self.shared.audio.store(audio, Ordering::Release);
        // The first approval is over: the host shows the sharing card from the next state on.
        self.shared.shown.store(true, Ordering::Release);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        self.stopping.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.link.send(&ToHost::Ended);
        if let Ok(mut slot) = self.link.session.lock() {
            *slot = None;
        }
    }
}

#[derive(Clone)]
pub struct Asker {
    shared: Arc<Shared>,
    link: Arc<Link>,
}
impl Asker {
    /// The first approval. Anything but an explicit Allow once declines.
    pub fn ask_first(
        &self,
        request: &FirstRequest,
        pending: &AtomicBool,
        deadline: Instant,
    ) -> Access {
        let prompt = Prompt {
            id: 0,
            kind: PromptKind::First,
            controller: self.shared.controller.clone(),
            session: self.shared.session.clone(),
            display: request.display.clone(),
            control: request.control,
            unlimited: request.unlimited,
            withheld: request.withheld.clone(),
            folder: false,
            detail: if request.remember {
                "After this, this browser connects without asking.".into()
            } else {
                String::new()
            },
            deadline_ms: 0,
        };
        match self.link.ask(prompt, pending, deadline) {
            Some(answer) => Access {
                decision: if answer.control && request.control {
                    Decision::Control
                } else {
                    Decision::View
                },
                files: answer.files,
                recording: answer.recording,
                audio: answer.audio,
            },
            None => Access::DECLINED,
        }
    }
}

/// A request for more access during a session. False for everything except an explicit Allow once.
pub fn request_live_permission(
    controller: &str,
    pending: Arc<AtomicBool>,
    deadline: Instant,
    display: &str,
    session: &str,
    scope: LivePermission,
) -> Result<bool, Error> {
    let Some(link) = link() else {
        return Ok(false);
    };
    let prompt = Prompt {
        id: 0,
        kind: PromptKind::More,
        controller: controller.to_owned(),
        session: session.to_owned(),
        display: display.to_owned(),
        control: false,
        unlimited: false,
        withheld: Vec::new(),
        folder: cfg!(target_os = "linux") && scope == LivePermission::Drive,
        detail: scope.detail().to_owned(),
        deadline_ms: 0,
    };
    let Some(answer) = link.ask(prompt, &pending, deadline) else {
        return Ok(false);
    };
    #[cfg(target_os = "linux")]
    if scope == LivePermission::Drive {
        crate::folder_picker::chosen(answer.folder);
    }
    #[cfg(not(target_os = "linux"))]
    drop(answer.folder);
    Ok(true)
}

/// For the hidden-desktop guard test in `capture`: a request made while the input desktop is not the one being
/// shared declines at once and never reaches the host.
#[cfg(test)]
pub(crate) fn declines_on_a_desktop_that_gets_no_input() -> bool {
    use std::sync::Mutex as StdMutex;
    struct Sink(Arc<StdMutex<usize>>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            *self.0.lock().unwrap() += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let written = Arc::new(StdMutex::new(0));
    let link = Link::new(
        Some(Box::new(Sink(written.clone()))),
        Arc::new(AtomicBool::new(true)),
        true,
    );
    let pending = AtomicBool::new(true);
    let prompt = Prompt {
        id: 0,
        kind: PromptKind::First,
        controller: "guard-test@example.invalid".into(),
        session: "S-0000".into(),
        display: "Primary display".into(),
        control: false,
        unlimited: false,
        withheld: Vec::new(),
        folder: false,
        detail: String::new(),
        deadline_ms: 0,
    };
    link.ask(prompt, &pending, Instant::now() + Duration::from_secs(1))
        .is_none()
        && *written.lock().unwrap() == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[derive(Clone, Default)]
    struct Sink(Arc<StdMutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Sink {
        fn lines(&self) -> Vec<ToHost> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|line| wire::parse_to_host(line).unwrap())
                .collect()
        }
    }

    fn linked() -> (Arc<Link>, Sink, Arc<AtomicBool>) {
        let sink = Sink::default();
        let active = Arc::new(AtomicBool::new(true));
        let link = Arc::new(Link::new(
            Some(Box::new(sink.clone())),
            active.clone(),
            false,
        ));
        (link, sink, active)
    }
    fn prompt() -> Prompt {
        Prompt {
            id: 0,
            kind: PromptKind::First,
            controller: "viewer@example.test".into(),
            session: "S-0000".into(),
            display: "Primary display".into(),
            control: true,
            unlimited: false,
            withheld: Vec::new(),
            folder: false,
            detail: String::new(),
            deadline_ms: 0,
        }
    }
    /// Asks on a thread and answers `reply` (given the prompt id) from this one.
    fn ask_with(
        link: &Arc<Link>,
        sink: &Sink,
        wait: Duration,
        reply: impl Fn(u32) -> Vec<String>,
    ) -> Option<Answer> {
        let asking = link.clone();
        let pending = Arc::new(AtomicBool::new(true));
        let handle = thread::spawn(move || asking.ask(prompt(), &pending, Instant::now() + wait));
        let id = loop {
            if let Some(ToHost::Prompt(prompt)) = sink.lines().first() {
                break prompt.id;
            }
            thread::sleep(Duration::from_millis(5));
        };
        for line in reply(id) {
            link.handle(&line);
        }
        handle.join().unwrap()
    }
    fn answer(id: u32, allow: bool) -> String {
        wire::encode(&ToHelper::Answer {
            id,
            allow,
            control: true,
            files: true,
            recording: false,
            audio: false,
            folder: None,
        })
    }

    #[test]
    fn turning_off_takes_back_everything_that_was_allowed() {
        let (link, _, active) = linked();
        let shared = Arc::new(Shared {
            active,
            connected: Arc::new(AtomicBool::new(true)),
            control: Arc::new(AtomicBool::new(true)),
            extras: Arc::new(AtomicU8::new(u8::MAX)),
            desktop: true,
            controller: "viewer@example.test".into(),
            session: "S-0000".into(),
            audio: AtomicBool::new(false),
            deadline: Mutex::new(None),
            shown: AtomicBool::new(true),
        });
        *link.session.lock().unwrap() = Some(shared.clone());
        assert_eq!(
            link.snapshot(&shared).more,
            ["shared folder", "printing", "clipboard", "screen text"]
        );
        link.handle(&wire::encode(&ToHelper::RevokeExtras));
        let after = link.snapshot(&shared);
        assert!(!after.files && !after.recording && after.more.is_empty());
    }

    #[test]
    fn only_an_explicit_allow_for_the_pending_prompt_approves() {
        let (link, sink, _) = linked();
        let got = ask_with(&link, &sink, Duration::from_secs(5), |id| {
            vec![answer(id, true)]
        });
        let got = got.expect("approved");
        assert!(got.allow && got.control && got.files && !got.recording);
    }

    #[test]
    fn a_decline_wrong_id_or_duplicate_never_approves() {
        let (link, sink, _) = linked();
        assert!(
            ask_with(&link, &sink, Duration::from_secs(5), |id| vec![answer(
                id, false
            )])
            .is_none()
        );
        let (link, sink, _) = linked();
        // A forged id is ignored, so the request runs out of time and declines.
        assert!(
            ask_with(&link, &sink, Duration::from_millis(200), |id| vec![answer(
                id + 7,
                true
            )])
            .is_none()
        );
        // A late answer after the request ended is ignored too.
        link.handle(&answer(1, true));
        assert!(link.pending.lock().unwrap().is_none());
    }

    #[test]
    fn the_first_answer_wins_and_a_second_request_waits_its_turn() {
        let (link, sink, _) = linked();
        let got = ask_with(&link, &sink, Duration::from_secs(5), |id| {
            vec![answer(id, false), answer(id, true)]
        });
        assert!(
            got.is_none(),
            "a later allow cannot override the first answer"
        );
        let (link, _sink, _) = linked();
        *link.pending.lock().unwrap() = Some(Pending {
            id: 9,
            answer: None,
        });
        let pending = AtomicBool::new(true);
        assert!(link
            .ask(prompt(), &pending, Instant::now() + Duration::from_secs(1))
            .is_none());
    }

    #[test]
    fn an_unanswered_request_declines_at_its_deadline_and_is_withdrawn() {
        let (link, sink, _) = linked();
        let started = Instant::now();
        assert!(ask_with(&link, &sink, Duration::from_millis(150), |_| vec![]).is_none());
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(matches!(sink.lines().last(), Some(ToHost::Withdraw { .. })));
    }

    #[test]
    fn a_cancelled_request_declines_even_if_allowed_afterwards() {
        let (link, sink, _) = linked();
        let pending = Arc::new(AtomicBool::new(true));
        let asking = link.clone();
        let flag = pending.clone();
        let handle = thread::spawn(move || {
            asking.ask(prompt(), &flag, Instant::now() + Duration::from_secs(5))
        });
        while sink.lines().is_empty() {
            thread::sleep(Duration::from_millis(5));
        }
        pending.store(false, Ordering::Release);
        link.handle(&answer(1, true));
        assert!(handle.join().unwrap().is_none());
    }

    #[test]
    fn with_no_host_everything_declines() {
        let active = Arc::new(AtomicBool::new(true));
        let link = Link::new(None, active, false);
        let pending = AtomicBool::new(true);
        assert!(link
            .ask(prompt(), &pending, Instant::now() + Duration::from_secs(1))
            .is_none());
    }

    #[test]
    fn a_silent_host_ends_the_session_after_the_lease() {
        let (link, _, active) = linked();
        let now = Instant::now();
        assert!(!link.check_lease(now + Duration::from_secs(LEASE_SECONDS - 1)));
        assert!(active.load(Ordering::Acquire));
        assert!(link.check_lease(now + Duration::from_secs(LEASE_SECONDS + 1)));
        assert!(!active.load(Ordering::Acquire));
        // A heartbeat renews it.
        let (link, _, active) = linked();
        link.handle(&wire::encode(&ToHelper::Alive));
        assert!(!link.check_lease(Instant::now() + Duration::from_secs(2)));
        assert!(active.load(Ordering::Acquire));
    }

    #[test]
    fn stop_a_malformed_line_and_a_closed_pipe_all_end_the_session() {
        for input in [
            wire::encode(&ToHelper::Stop),
            "stop\n".to_owned(),
            "{\"t\":\"nonsense\"}\n".to_owned(),
            format!("{}\n", "x".repeat(MAX_LINE + 10)),
            String::new(),
        ] {
            let (link, _, active) = linked();
            link.read_lines(std::io::Cursor::new(input.clone().into_bytes()));
            assert!(!active.load(Ordering::Acquire), "input {input:?}");
        }
    }

    #[test]
    fn a_stop_while_waiting_declines() {
        let (link, sink, active) = linked();
        let got = ask_with(&link, &sink, Duration::from_secs(5), |_| {
            active.store(false, Ordering::Release);
            vec![]
        });
        assert!(got.is_none());
    }
}
