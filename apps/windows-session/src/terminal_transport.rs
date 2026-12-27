//! A terminal on the owner's one connection (ADR 0080): Windows PowerShell in a pseudoconsole, as the signed-in owner and
//! with this process's own (unelevated) rights. The worker opens the `beacon-terminal-v1` lane only when the viewer asks.
//!
//! Viewer to computer: binary is what was typed; text is JSON: `start` (cols, rows), `size` (cols, rows) and `seen` (bytes
//! of output shown since the last one). Computer to viewer: binary is output; text is `started`, `waiting` (locked or
//! paused), `exited` (code) and `failed`. Nothing typed or shown is ever logged.
use crate::channel::Channel;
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
        Pipes::CreatePipe,
        SystemInformation::GetSystemDirectoryW,
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
            InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute,
            WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
            INFINITE, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            STARTF_USESTDHANDLES, STARTUPINFOEXW,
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

/// Starts the shell in a new pseudoconsole: the console, the process, what it takes and what it says.
fn launch((cols, rows): Size) -> std::io::Result<(Console, Handle, File, File)> {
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
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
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
        unsafe { CloseHandle(started.hThread) };
        Ok(Handle(started.hProcess))
    })();
    match process {
        Ok(process) => Ok((console, process, input, output)),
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
    typed: std::sync::mpsc::Sender<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
    output: tokio::sync::mpsc::Receiver<Vec<u8>>,
    exit: tokio::sync::oneshot::Receiver<u32>,
}
impl Shell {
    fn start(size: Size) -> std::io::Result<Self> {
        let (console, process, mut input, mut output) = launch(size)?;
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
                        Some("start") if shell.is_none() => wanted = size(&body),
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
                let started = tokio::task::spawn_blocking(move || Shell::start(size)).await;
                let reply = match started {
                    Ok(Ok(running)) => {
                        shell = Some(running);
                        crate::relay_host::note("terminal opened");
                        json!({"type":"started"})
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
    if shell.take().is_some() {
        crate::relay_host::note("terminal closed");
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
