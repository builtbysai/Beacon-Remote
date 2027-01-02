//! A terminal on the owner's one connection (ADR 0080): Windows PowerShell in a pseudoconsole, as the signed-in owner and
//! with this process's own (unelevated) rights. The worker opens the `beacon-terminal-v1` lane only when the viewer asks.
//!
//! Viewer to computer: binary is what was typed; text is JSON: `start` (cols, rows, and `finish` with `minutes` for Let it
//! finish), `finish` (on, minutes), `close` (the person closed it), `size` (cols, rows) and `seen` (bytes of output shown since the last one). Computer to
//! viewer: binary is output; text is `started`, `resumed` (a terminal that ran on alone, taken up again), `finishing` (on,
//! minutes), `waiting` (locked or paused), `exited` (code) and `failed`. Nothing typed or shown is ever logged.
//!
//! Let it finish (ADR 0080, item 9): if the connection ends while it is on, the shell is kept here, takes no input, and
//! ends with everything it started once its command ends, its time passes, or it may not go on.
use crate::channel::Channel;
use beacon_remote_session::terminal_linger::{self as linger, Alone, Ending, Kept, Now};
use bytes::BytesMut;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use webrtc::data_channel::DataChannelEvent;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Console::{ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON},
        JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject},
        Pipes::CreatePipe,
        SystemInformation::GetSystemDirectoryW,
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
            InitializeProcThreadAttributeList, ResumeThread, TerminateProcess,
            UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED,
            CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
            PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES,
            STARTUPINFOEXW,
        },
    },
};

/// Output sent but not yet shown by the viewer, at most.
const WINDOW: usize = 256 * 1024;
/// Typed or pasted text the shell has not taken yet, at most.
const TYPED: usize = 8 * 1024 * 1024;
const CHUNK: usize = 16 * 1024;
/// How long a shell gets to end by itself once its console has closed.
const SHELL_END_MS: u32 = 2000;

type Size = (i16, i16);

fn size(body: &Value) -> Option<Size> {
    let side = |key: &str, least: u64| {
        body[key]
            .as_u64()
            .filter(|value| (least..=500).contains(value))
            .map(|value| value as i16)
    };
    Some((side("cols", 2)?, side("rows", 1)?))
}

/// The pseudoconsole, closed once: closing it ends the shell and every console program in it.
struct Console(Mutex<Option<HPCON>>);
impl Console {
    fn resize(&self, (cols, rows): Size) {
        if let Ok(console) = self.0.lock() {
            if let Some(console) = *console {
                unsafe { ResizePseudoConsole(console, COORD { X: cols, Y: rows }) };
            }
        }
    }
    /// May wait until the remaining output has been read, so never on an async thread.
    fn close(&self) {
        let console = self.0.lock().ok().and_then(|mut console| console.take());
        if let Some(console) = console {
            unsafe { ClosePseudoConsole(console) };
        }
    }
}

struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Handle {
    /// Ends the process if closing its console did not. A shell closed while it is still starting can miss that its
    /// console is gone and would stay, with nobody able to reach it.
    fn end(&self) {
        unsafe {
            if WaitForSingleObject(self.0, SHELL_END_MS) == WAIT_TIMEOUT {
                TerminateProcess(self.0, 1);
            }
        }
    }
    /// The process's exit code, once it has ended.
    fn wait(&self) -> u32 {
        let mut code = 0u32;
        unsafe {
            if WaitForSingleObject(self.0, INFINITE) == WAIT_OBJECT_0 {
                GetExitCodeProcess(self.0, &mut code);
            }
        }
        code
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Everything the shell starts, so a terminal that ran on alone can be ended with all of it. Closing the job leaves what
/// runs in it alone, so an ordinary terminal still ends as it always did: its console programs with it, programs with a
/// window of their own going on (ADR 0080, item 7).
struct Job(HANDLE);
unsafe impl Send for Job {}
unsafe impl Sync for Job {}
impl Job {
    fn new() -> std::io::Result<Self> {
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(last_error());
        }
        Ok(Self(job))
    }
    /// Ends the shell and everything it started.
    fn end(&self) {
        unsafe { TerminateJobObject(self.0, 1) };
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn last_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

fn pipe() -> std::io::Result<(File, File)> {
    use std::os::windows::io::FromRawHandle;
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(last_error());
    }
    Ok(unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) })
}

/// Windows' own PowerShell, by its full path: never searched for.
fn shell_path() -> std::io::Result<String> {
    let mut buffer = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(last_error());
    }
    Ok(format!(
        r"{}\WindowsPowerShell\v1.0\powershell.exe",
        String::from_utf16_lossy(&buffer[..length])
    ))
}

/// Starts the shell in a new pseudoconsole: the console, the process, its job, what it takes and what it says.
fn launch((cols, rows): Size) -> std::io::Result<(Console, Handle, Job, File, File)> {
    use std::os::windows::io::AsRawHandle;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (shell_input, input) = pipe()?;
    let (output, shell_output) = pipe()?;
    let mut console: HPCON = 0;
    let made = unsafe {
        CreatePseudoConsole(
            COORD { X: cols, Y: rows },
            shell_input.as_raw_handle() as _,
            shell_output.as_raw_handle() as _,
            0,
            &mut console,
        )
    };
    if made < 0 {
        return Err(std::io::Error::from_raw_os_error(made));
    }
    let console = Console(Mutex::new(Some(console)));
    let job = match Job::new() {
        Ok(job) => job,
        Err(error) => {
            console.close();
            return Err(error);
        }
    };
    // The pseudoconsole has its own copies; with these closed, its end is the end of the output.
    drop((shell_input, shell_output));
    let process = (|| {
        let mut needed = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut needed) };
        // u64 storage keeps the list aligned.
        let mut storage = vec![0u64; needed.div_ceil(8)];
        let list = storage.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut needed) } == 0 {
            return Err(last_error());
        }
        let value = console
            .0
            .lock()
            .ok()
            .and_then(|console| *console)
            .unwrap_or(0);
        let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        // Without this the shell would get copies of this process's own redirected input and output instead.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
        startup.lpAttributeList = list;
        let program = shell_path()?;
        let mut command = wide(&format!("\"{program}\" -NoLogo"));
        let home = std::env::var("USERPROFILE").ok().map(|home| wide(&home));
        let mut started: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                value as *const _,
                std::mem::size_of::<HPCON>(),
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0
                && CreateProcessW(
                    wide(&program).as_ptr(),
                    command.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    // Held until it is in its job, so nothing it starts can escape the job.
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                    std::ptr::null(),
                    home.as_ref().map_or(std::ptr::null(), |home| home.as_ptr()),
                    &startup.StartupInfo,
                    &mut started,
                ) != 0
        };
        let error = last_error();
        unsafe { DeleteProcThreadAttributeList(list) };
        if !ok {
            return Err(error);
        }
        let process = Handle(started.hProcess);
        let joined = unsafe { AssignProcessToJobObject(job.0, started.hProcess) } != 0;
        let error = last_error();
        if !joined {
            unsafe {
                TerminateProcess(started.hProcess, 1);
                CloseHandle(started.hThread);
            }
            return Err(error);
        }
        unsafe {
            ResumeThread(started.hThread);
            CloseHandle(started.hThread);
        }
        Ok(process)
    })();
    match process {
        Ok(process) => Ok((console, process, job, input, output)),
        Err(error) => {
            drop(output);
            console.close();
            Err(error)
        }
    }
}

struct Shell {
    console: Arc<Console>,
    process: Arc<Handle>,
    job: Job,
    typed: std::sync::mpsc::Sender<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
    output: tokio::sync::mpsc::Receiver<Vec<u8>>,
    exit: tokio::sync::oneshot::Receiver<u32>,
}
impl Shell {
    fn start(size: Size) -> std::io::Result<Self> {
        let (console, process, job, mut input, mut output) = launch(size)?;
        let console = Arc::new(console);
        let process = Arc::new(process);
        let (typed, to_type) = std::sync::mpsc::channel::<Vec<u8>>();
        let waiting = Arc::new(AtomicUsize::new(0));
        let taken = waiting.clone();
        std::thread::spawn(move || {
            for bytes in to_type {
                let written = input.write_all(&bytes);
                taken.fetch_sub(bytes.len(), Ordering::AcqRel);
                if written.is_err() {
                    break;
                }
            }
        });
        let (said, receiver) = tokio::sync::mpsc::channel(2);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; CHUNK];
            // Read to the end even when nobody listens any more: closing the console waits for that.
            while let Ok(length @ 1..) = output.read(&mut buffer) {
                let _ = said.blocking_send(buffer[..length].to_vec());
            }
        });
        let (done, exit) = tokio::sync::oneshot::channel();
        let (ended, watched) = (console.clone(), process.clone());
        std::thread::spawn(move || {
            let _ = done.send(watched.wait());
            // The rest of its output comes out, then the output ends.
            ended.close();
        });
        Ok(Self {
            console,
            process,
            job,
            typed,
            waiting,
            output: receiver,
            exit,
        })
    }
    /// False if the shell has stopped taking input for good.
    fn type_in(&self, bytes: Vec<u8>) -> bool {
        self.waiting.fetch_add(bytes.len(), Ordering::AcqRel) + bytes.len() <= TYPED
            && self.typed.send(bytes).is_ok()
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        // Nobody reads any more, so the reading thread runs to the end and closing cannot wait for it.
        self.output.close();
        let (console, process) = (self.console.clone(), self.process.clone());
        std::thread::spawn(move || {
            console.close();
            process.end();
        });
    }
}

/// A terminal running on alone after its connection ended (ADR 0080, item 9). One at a time.
struct Lingering {
    shell: Shell,
    kept: Kept,
    alone: Alone,
    /// The connection that opened it, which the server checks.
    lease: String,
    minutes: u64,
    /// The server's answer since the last look, and whether a question is on its way.
    allowed: Option<bool>,
    asking: bool,
}
static LINGERING: Mutex<Option<Lingering>> = Mutex::new(None);

fn lingering() -> std::sync::MutexGuard<'static, Option<Lingering>> {
    LINGERING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the owner chose "Go offline" (ADR 0126): the app's note in this user's registry. Anything but a clear "no"
/// counts as yes, so a terminal never runs on because the note could not be read.
fn offline() -> bool {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    };
    const NOT_FOUND: u32 = 2;
    let path: Vec<u16> = "Software\\BeaconRemoteOffline"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut key = std::ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status == 0 {
        unsafe { RegCloseKey(key) };
    }
    status != NOT_FOUND
}

/// Milliseconds since 1970 when the terminal ends at the latest.
fn until_ms(alone: &Alone) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    now + alone.left(std::time::Instant::now()).as_millis() as u64
}

/// Keeps a terminal whose connection ended, if Let it finish was on. Returns it if it cannot be kept.
fn keep(shell: Shell, minutes: u64, lease: &str) -> Option<Shell> {
    if offline() || uuid::Uuid::parse_str(lease).is_err() {
        return Some(shell);
    }
    let mut kept = lingering();
    if kept.is_some() {
        return Some(shell);
    }
    // A Stop pressed for an earlier terminal does not count for this one.
    crate::ui_bridge::take_terminal_stop();
    *kept = Some(Lingering {
        shell,
        kept: Kept::default(),
        alone: Alone::new(std::time::Instant::now(), linger::limit(Some(minutes))),
        lease: lease.to_owned(),
        minutes,
        allowed: None,
        asking: false,
    });
    drop(kept);
    crate::relay_host::note(&format!("terminal runs on alone, up to {minutes} minutes"));
    tokio::spawn(watch());
    None
}

/// Takes a terminal that runs alone back into a new connection, with what it said meanwhile.
fn take_up() -> Option<(Shell, Vec<u8>, u64)> {
    let mut lingering = lingering().take()?;
    let mut said = lingering.kept.take();
    // What it said since the last look.
    while let Ok(bytes) = lingering.shell.output.try_recv() {
        said.extend(bytes);
    }
    crate::relay_host::note("terminal taken up again");
    Some((lingering.shell, said, lingering.minutes))
}

enum Step {
    Wait,
    Ask(String, u64),
    End(Box<Lingering>, Ending),
}

/// Watches the terminal that runs alone until it ends or a new connection takes it up.
async fn watch() {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let step = {
            let mut guard = lingering();
            let Some(alone) = guard.as_mut() else { return };
            // Its output is kept, and read on so it never waits for a reader.
            let mut ended_output = false;
            loop {
                match alone.shell.output.try_recv() {
                    Ok(bytes) => alone.kept.push(&bytes),
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        ended_output = true;
                        break;
                    }
                }
            }
            let now = std::time::Instant::now();
            let known = Now {
                exited: ended_output
                    .then(|| alone.shell.exit.try_recv().ok())
                    .flatten(),
                stop: crate::ui_bridge::take_terminal_stop(),
                offline: offline(),
                allowed: alone.allowed.take(),
            };
            match alone.alone.ending(now, known) {
                Some(ending) => Step::End(Box::new(guard.take().expect("checked")), ending),
                None if !alone.asking && alone.alone.ask(now) => {
                    alone.asking = true;
                    Step::Ask(alone.lease.clone(), until_ms(&alone.alone))
                }
                None => Step::Wait,
            }
        };
        match step {
            Step::Wait => {}
            Step::Ask(lease, until) => {
                tokio::spawn(async move {
                    let answer = crate::ui_bridge::terminal_alone(&lease, until).await;
                    if let Some(alone) = lingering().as_mut().filter(|alone| alone.lease == lease) {
                        alone.allowed = answer;
                        alone.asking = false;
                    }
                });
            }
            Step::End(alone, ending) => {
                let Lingering { shell, lease, .. } = *alone;
                // The shell and everything it started, together.
                shell.job.end();
                drop(shell);
                crate::relay_host::note(&format!("terminal that ran alone {}", ending.words()));
                crate::ui_bridge::terminal_ended(&lease, ending);
                return;
            }
        }
    }
}

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    // The viewer may close the terminal and open it again on one connection.
    tokio::spawn(async move { while serve(&lane, &authority).await {} })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve(lane: &Arc<dyn Channel>, authority: &crate::input_transport::Authority) -> bool {
    let mut open = false;
    let mut shell: Option<Shell> = None;
    // The size of a terminal that was asked for and has not started yet.
    let mut wanted: Option<Size> = None;
    let mut told_waiting = false;
    let mut unseen = 0usize;
    // Let it finish, in minutes, for this connection's terminal; none while it is off.
    let mut finish: Option<u64> = None;
    let finish_of = |body: &Value| {
        (body["finish"] == true || body["on"] == true)
            .then(|| body["minutes"].as_u64())
            .map(|minutes| {
                minutes
                    .unwrap_or(linger::DEFAULT_MINUTES)
                    .clamp(1, linger::MAX_MINUTES)
            })
    };
    let tell_finish = |finish: Option<u64>| json!({"type":"finishing","on":finish.is_some(),"minutes":finish.unwrap_or(0)});
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let tell = |message: Value| async move { lane.send_text(&message.to_string()).await.is_ok() };
    let again = loop {
        let serving = || authority.live() && !crate::pause::is_paused();
        tokio::select! {
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnOpen) => open = true,
                Some(DataChannelEvent::OnMessage(message)) if open => {
                    if !message.is_string {
                        // Nothing typed reaches a locked or paused computer.
                        if let Some(running) = shell.as_ref().filter(|_| serving()) {
                            if !running.type_in(message.data.to_vec()) {
                                shell = None;
                                tell(json!({"type":"failed"})).await;
                            }
                        }
                        continue;
                    }
                    let Ok(body) = serde_json::from_slice::<Value>(&message.data) else { continue };
                    match body["type"].as_str() {
                        Some("start") if shell.is_none() => {
                            wanted = size(&body);
                            finish = finish_of(&body);
                        }
                        // The person closed the terminal: it ends now, whatever Let it finish says.
                        Some("close") => {
                            if shell.take().is_some() {
                                crate::relay_host::note("terminal closed");
                            }
                            finish = None;
                        }
                        Some("finish") => {
                            finish = finish_of(&body);
                            if shell.is_some() {
                                tell(tell_finish(finish)).await;
                            }
                        }
                        Some("size") => {
                            let Some(size) = size(&body) else { continue };
                            if let Some(shell) = shell.as_ref() {
                                shell.console.resize(size);
                            } else if wanted.is_some() {
                                wanted = Some(size);
                            }
                        }
                        Some("seen") => {
                            let seen = body["bytes"].as_u64().unwrap_or(0);
                            unseen = unseen.saturating_sub(usize::try_from(seen).unwrap_or(usize::MAX));
                        }
                        _ => {}
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => break true,
                None => break false,
                Some(_) => {}
            },
            _ = tick.tick() => {
                if authority.ended() {
                    if let (Some(running), Some(minutes)) = (shell.take(), finish) {
                        drop(keep(running, minutes, &authority.session));
                    }
                    shell = None;
                    wanted = None;
                    continue;
                }
                let Some(size) = wanted else { continue };
                if !serving() {
                    if !told_waiting {
                        told_waiting = tell(json!({"type":"waiting"})).await;
                    }
                    continue;
                }
                wanted = None;
                told_waiting = false;
                unseen = 0;
                // A terminal that ran on alone is taken up, with what it said meanwhile, at this page's size.
                if let Some((running, said, minutes)) = take_up() {
                    running.console.resize(size);
                    tell(json!({"type":"resumed"})).await;
                    for part in said.chunks(CHUNK) {
                        unseen += part.len();
                        let _ = lane.send(BytesMut::from(part)).await;
                    }
                    finish = finish.or(Some(minutes));
                    tell(tell_finish(finish)).await;
                    shell = Some(running);
                    continue;
                }
                let started = tokio::task::spawn_blocking(move || Shell::start(size)).await;
                let reply = match started {
                    Ok(Ok(running)) => {
                        shell = Some(running);
                        crate::relay_host::note("terminal opened");
                        if finish.is_some() {
                            tell(json!({"type":"started"})).await;
                            tell_finish(finish)
                        } else {
                            json!({"type":"started"})
                        }
                    }
                    Ok(Err(error)) => {
                        crate::relay_host::note(&format!("terminal did not start: {error}"));
                        json!({"type":"failed"})
                    }
                    Err(_) => json!({"type":"failed"}),
                };
                tell(reply).await;
            }
            said = async { shell.as_mut().expect("checked").output.recv().await },
                if shell.is_some() && unseen < WINDOW && serving() =>
            {
                if let Some(bytes) = said {
                    unseen += bytes.len();
                    let _ = lane.send(BytesMut::from(&bytes[..])).await;
                    continue;
                }
                // Everything it said has been sent.
                if let Some(mut ended) = shell.take() {
                    let code = ended.exit.try_recv().unwrap_or(0);
                    crate::relay_host::note("terminal closed");
                    tell(json!({"type":"exited","code":code})).await;
                }
            }
        }
    };
    // The lane ended without the person closing the terminal: with Let it finish on, the shell runs on alone.
    if let Some(running) = shell.take() {
        let kept = match finish {
            Some(minutes) => keep(running, minutes, &authority.session),
            None => Some(running),
        };
        if kept.is_some() {
            crate::relay_host::note("terminal closed");
        }
    }
    again
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_shell_runs_waits_for_its_reader_and_ends() {
        let mut shell = Shell::start((100, 30)).unwrap();
        // The output is what a terminal draws, so look for a word that is not in what was typed.
        assert!(shell.type_in(b"'be'+'acon'; $Host.UI.RawUI.WindowSize.Width\r".to_vec()));
        let mut seen = String::new();
        tokio::time::timeout(Duration::from_secs(30), async {
            while !(seen.contains("beacon") && seen.contains("100")) {
                seen += &String::from_utf8_lossy(&shell.output.recv().await.unwrap());
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{seen}"));
        assert!(shell.type_in(b"exit 7\r".to_vec()));
        tokio::time::timeout(Duration::from_secs(20), async {
            while shell.output.recv().await.is_some() {}
        })
        .await
        .expect("the output ends with the shell");
        assert_eq!(shell.exit.try_recv(), Ok(7));
        // A program that prints without end is held back, and dropping the terminal ends it.
        let mut endless = Shell::start((80, 25)).unwrap();
        assert!(endless.type_in(b"while(1){'x'*200}\r".to_vec()));
        endless.output.recv().await.unwrap();
        let exit = std::mem::replace(&mut endless.exit, tokio::sync::oneshot::channel().1);
        drop(endless);
        tokio::time::timeout(Duration::from_secs(20), exit)
            .await
            .expect("closing the terminal ends its shell")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_terminal_closed_while_its_shell_starts_leaves_nothing_running() {
        // Closed at once, several times, and at moments through the shell's start.
        for wait in [0, 0, 0, 0, 20, 60, 120, 200, 300] {
            let mut shell = Shell::start((80, 25)).unwrap();
            let exit = std::mem::replace(&mut shell.exit, tokio::sync::oneshot::channel().1);
            tokio::time::sleep(Duration::from_millis(wait)).await;
            drop(shell);
            tokio::time::timeout(Duration::from_secs(20), exit)
                .await
                .unwrap_or_else(|_| panic!("still running when closed after {wait} ms"))
                .unwrap();
        }
    }

    /// Reads output until `done` says enough, or fails after `seconds`.
    async fn read_until(shell: &mut Shell, seconds: u64, done: impl Fn(&str) -> bool) -> String {
        let mut seen = String::new();
        tokio::time::timeout(Duration::from_secs(seconds), async {
            while !done(&seen) {
                match shell.output.recv().await {
                    Some(bytes) => seen += &String::from_utf8_lossy(&bytes),
                    None => break,
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{seen}"));
        seen
    }

    fn running(pid: u32) -> bool {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            return false;
        }
        let alive = unsafe { WaitForSingleObject(process, 0) } == WAIT_TIMEOUT;
        unsafe { CloseHandle(process) };
        alive
    }

    // One test for all of Let it finish: it uses the one terminal that may run alone.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_terminal_left_to_finish_is_kept_taken_up_and_ends_with_all_it_started() {
        let lease = "5f0e3a52-6a11-4f8e-9d55-0c6a6c2b9a10";
        // Kept when its connection ends, with what it says meanwhile; taken up by the next one.
        let mut shell = Shell::start((100, 30)).unwrap();
        assert!(shell.type_in(b"Start-Sleep 1; 'fin'+'ished'\r".to_vec()));
        read_until(&mut shell, 30, |seen| seen.contains("Start-Sleep")).await;
        assert!(keep(shell, 1, lease).is_none(), "kept to finish");
        tokio::time::sleep(Duration::from_secs(4)).await;
        let (mut shell, said, minutes) = take_up().expect("taken up");
        assert_eq!(minutes, 1);
        assert!(
            String::from_utf8_lossy(&said).contains("finished"),
            "{}",
            String::from_utf8_lossy(&said)
        );
        assert!(take_up().is_none(), "only once");

        // Ended with everything it started: a program it left running goes too.
        assert!(shell.type_in(
            b"$p = Start-Process ping -ArgumentList '-n','600','127.0.0.1' -PassThru -WindowStyle Hidden; 'PI'+'D='+$p.Id+'=END'\r"
                .to_vec()
        ));
        let seen = read_until(&mut shell, 30, |seen| {
            seen.split("PID=")
                .nth(1)
                .is_some_and(|rest| rest.contains("=END"))
        })
        .await;
        let digits = seen
            .split("PID=")
            .nth(1)
            .and_then(|rest| rest.split("=END").next())
            .unwrap_or_default();
        let pid: u32 = digits.trim().parse().unwrap_or_else(|_| panic!("{seen}"));
        assert!(running(pid));
        assert!(keep(shell, 1, lease).is_none());
        let (shell, _, _) = take_up().expect("taken up again");
        shell.job.end();
        drop(shell);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!running(pid), "what it started was ended too");

        // Left alone, it ends by itself once its command ends, and is no longer kept.
        let mut shell = Shell::start((80, 25)).unwrap();
        assert!(shell.type_in(b"Start-Sleep 2; exit 5\r".to_vec()));
        read_until(&mut shell, 30, |seen| seen.contains("exit 5")).await;
        assert!(keep(shell, 1, lease).is_none());
        tokio::time::timeout(Duration::from_secs(30), async {
            while lingering().is_some() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("it ended by itself");

        // A connection that is not a number is never kept.
        let shell = Shell::start((80, 25)).unwrap();
        let back = keep(shell, 1, "not-a-lease");
        assert!(back.is_some());
    }

    #[test]
    fn only_sensible_sizes_are_taken() {
        assert_eq!(size(&json!({"cols":80,"rows":25})), Some((80, 25)));
        for refused in [
            json!({"cols":0,"rows":25}),
            json!({"cols":80}),
            json!({"cols":80,"rows":70000}),
            json!({"cols":-5,"rows":5}),
        ] {
            assert_eq!(size(&refused), None, "{refused}");
        }
    }
}
