use crate::{display_version, window::Window, OWNED};
use std::{
    cell::OnceCell,
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    core::{Interface, HSTRING, PCWSTR},
    Win32::{
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            Registry::{
                RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW,
                RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
                KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
            },
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
};

pub(crate) type Error = Box<dyn std::error::Error>;

// The package, each file compressed by the build script. Statics, so each is in the program once.
pub(crate) static AGENT: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/beacon-remote-agent.exe"));
pub(crate) static HOST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/beacon-remote-host.exe"));
pub(crate) static SESSION: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/beacon-remote-session.exe"));
pub(crate) static MANIFEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/manifest.json"));

/// One packaged file as it was before the build compressed it; damaged bytes are an error, never a damaged program.
pub(crate) fn unpack(packed: &[u8]) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut flate2::read::GzDecoder::new(packed), &mut bytes)?;
    Ok(bytes)
}

const UNINSTALLER: &str = "Uninstall Beacon Remote.exe";
const RUN_VALUE: &str = "BeaconRemoteHost";
/// What the programs keep in `BeaconRemote` of the person's local data folder, besides `REMOVAL_ORDERED`: the pairing, the
/// access choices, the settings and downloaded updates. Anything else there is not ours and stays.
const SAVED: &[&str] = &[
    "identity.dpapi",
    "identity.tmp",
    "access.dpapi",
    "access.tmp",
    "presence.lock",
    "removal.server",
    "clipboard-mode.txt",
    "clipboard-last-write.txt",
    "tray-told.txt",
    "drive-folder.txt",
    "print-printers.txt",
    "updates",
];
/// The name of an uninstaller that has done its work and waits to be deleted, followed by its process id.
const ASIDE: &str = "Uninstall Beacon Remote.";
/// Starts the uninstaller again at the next sign-in while a removal by the owner is unfinished (ADR 0081).
const REMOVAL_VALUE: &str = "BeaconRemoteRemoval";
/// What the last step of a removal by the owner needs: the agent, to tell the server, and the saved sign-in it signs with.
const AGENT_FILE: &str = "beacon-remote-agent.exe";
const REMOVAL_ORDERED: &str = "removal.ordered";
const NO_WINDOW: u32 = 0x0800_0000;

struct Context {
    silent: bool,
    window: OnceCell<Option<Window>>,
    sandbox: bool,
    install: PathBuf,
    credentials: PathBuf,
    shortcut: PathBuf,
    /// Where files sent to this computer arrive.
    received: Option<PathBuf>,
}

impl Context {
    fn new(silent: bool) -> Result<Self, Error> {
        let local = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?);
        let appdata = PathBuf::from(env::var_os("APPDATA").ok_or("APPDATA is not set")?);
        let sandbox = env::var("BEACON_SETUP_SANDBOX").is_ok_and(|value| value == "1");
        // The same folder as the session program's `received_folder`.
        let profile = if sandbox {
            Some(local.clone())
        } else {
            env::var_os("USERPROFILE").map(PathBuf::from)
        };
        Ok(Self {
            silent,
            window: OnceCell::new(),
            sandbox,
            received: profile.map(|folder| folder.join("Downloads").join("Beacon Remote")),
            install: local.join("Programs").join("Beacon Remote"),
            credentials: local.join("BeaconRemote"),
            shortcut: appdata
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Beacon Remote.lnk"),
        })
    }
    fn uninstall_key(&self) -> &'static str {
        if self.sandbox {
            "Software\\BeaconRemoteSetupTest\\Uninstall"
        } else {
            "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\BeaconRemote"
        }
    }
    /// The per-user `beaconremote:` link protocol: the workspace's "Open link" fills in this computer's pairing form.
    fn protocol_key(&self) -> &'static str {
        if self.sandbox {
            "Software\\BeaconRemoteSetupTest\\Classes\\beaconremote"
        } else {
            "Software\\Classes\\beaconremote"
        }
    }
    fn run_key(&self) -> &'static str {
        if self.sandbox {
            "Software\\BeaconRemoteSetupTest\\Run"
        } else {
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
        }
    }
    /// The one window, opened with the first thing to show. Never in silent mode.
    fn window(&self) -> Option<&Window> {
        if self.silent {
            return None;
        }
        self.window.get_or_init(Window::open).as_ref()
    }
    fn say(&self, title: &str, body: &str) {
        if let Some(window) = self.window() {
            window.say(title, body);
        }
    }
    fn working(&self, title: &str, body: &str) {
        if let Some(window) = self.window() {
            window.working(title, body);
        }
    }
    fn ask(&self, title: &str, body: &str, accept: &'static str, caution: bool) -> bool {
        self.silent
            || self
                .window()
                .is_some_and(|window| window.ask(title, body, accept, caution))
    }
}

pub fn run() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    // Started from a technician's link (the file is named for it): temporary support, not an install.
    let support = arguments
        .windows(2)
        .find(|pair| pair[0] == "--support")
        .map(|pair| pair[1].clone())
        .or_else(|| {
            env::current_exe()
                .ok()
                .and_then(|exe| crate::support::token_from_name(&exe))
        });
    if let Some(token) = support {
        if let Err(error) = crate::support::run(&token) {
            fail(None, &error);
        }
        return;
    }
    let silent = arguments.iter().any(|argument| argument == "--silent");
    let uninstall = arguments.iter().any(|argument| argument == "--uninstall");
    // The owner asked for this in their account (ADR 0039): no question, but it says so on screen.
    let by_owner = arguments
        .iter()
        .any(|argument| argument == "--removed-by-owner");
    let context = match Context::new(silent) {
        Ok(context) => context,
        Err(error) => {
            if silent {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return fail(None, &error);
        }
    };
    let result = if uninstall {
        remove(&context, by_owner)
    } else {
        add(&context)
    };
    match result {
        Ok(()) => {}
        Err(error) => fail(Some(&context), &error),
    }
}

/// Says what went wrong in the window already open, or in a new one when nothing had opened yet.
fn fail(context: Option<&Context>, error: &Error) {
    eprintln!("{error}");
    let title = "Beacon Remote could not finish";
    match context {
        Some(context) => context.say(title, &error.to_string()),
        None => {
            if let Some(window) = Window::open() {
                window.say(title, &error.to_string());
            }
        }
    }
    std::process::exit(1);
}

fn add(context: &Context) -> Result<(), Error> {
    if AGENT.is_empty() || HOST.is_empty() || SESSION.is_empty() {
        return Err("This is a development stub without the Beacon Remote programs inside.".into());
    }
    let fresh = !context.install.exists();
    let update = !fresh
        && context.credentials.join("identity.dpapi").exists()
        && !context.credentials.join(REMOVAL_ORDERED).exists();
    let (title, body, accept, working) = if update {
        (
            "Update Beacon Remote?",
            "This computer stays in your account and keeps its settings.",
            "Update",
            "Updating Beacon Remote…",
        )
    } else {
        (
            "Install Beacon Remote?",
            "It is installed for this Windows account and starts when you sign in to Windows. Next, your browser opens so you can add this computer \
             to your account.",
            "Install",
            "Installing Beacon Remote…",
        )
    };
    if !context.ask(title, body, accept, false) {
        return Ok(());
    }
    context.working(working, "This takes a few seconds.");
    if !fresh {
        // An uninstaller that still shows its last message is about to be deleted once it ends. One from before ADR 0081
        // would then take the new uninstaller with it, so that has to be over first.
        const IN_USE: i32 = 32;
        let ending = fs::OpenOptions::new()
            .write(true)
            .open(context.install.join(UNINSTALLER))
            .is_err_and(|error| error.raw_os_error() == Some(IN_USE));
        stop_running(&context.install);
        if ending {
            std::thread::sleep(std::time::Duration::from_secs(4));
        }
        fs::create_dir_all(&context.install)?;
    }
    let mut was_enabled = !fresh && autostart_value(context).is_some();
    // The owner had removed this computer and that was not finished yet. Installing again starts afresh: the pairing that
    // was removed goes, and the unfinished removal must not take the new installation with it.
    if context.credentials.join(REMOVAL_ORDERED).exists() {
        delete_value(context.run_key(), REMOVAL_VALUE)?;
        was_enabled = true;
        for name in ["identity.dpapi", "access.dpapi", REMOVAL_ORDERED] {
            remove_file(&context.credentials.join(name))?;
        }
    }
    let result = lay_down(context, fresh || was_enabled);
    if let Err(error) = result {
        if fresh {
            clean(context, false, false);
            remove_own_program(context);
        }
        return Err(error);
    }
    if !context.silent {
        // Straight on to adding this computer; an install that is already paired just opens its window.
        let host = Command::new(context.install.join("beacon-remote-host.exe"))
            .arg("--first-run")
            .current_dir(&context.install)
            .spawn()?;
        // This window is in front now; the app's own takes its place instead of opening behind the others.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(host.id());
        }
    }
    Ok(())
}

fn lay_down(context: &Context, autostart: bool) -> Result<(), Error> {
    fs::create_dir_all(&context.install)?;
    for (name, bytes) in [
        ("beacon-remote-agent.exe", AGENT),
        ("beacon-remote-host.exe", HOST),
        ("beacon-remote-session.exe", SESSION),
        ("manifest.json", MANIFEST),
    ] {
        let bytes = unpack(bytes).map_err(|error| {
            format!("{name} is damaged in this installer: {error}. Download it again.")
        })?;
        fs::write(context.install.join(name), bytes).map_err(|error| {
            format!("Could not write {name}: {error}. Close Beacon Remote and try again.")
        })?;
    }
    let uninstaller = context.install.join(UNINSTALLER);
    if env::current_exe()? != uninstaller {
        fs::copy(env::current_exe()?, &uninstaller)?;
    }
    let host = context.install.join("beacon-remote-host.exe");
    make_shortcut(&context.shortcut, &host, &context.install)?;
    register(context, &host, &uninstaller)?;
    register_links(context, &host)?;
    if autostart {
        set_string(
            context.run_key(),
            RUN_VALUE,
            &format!("\"{}\" --background", host.display()),
        )?;
    }
    Ok(())
}

fn remove(context: &Context, by_owner: bool) -> Result<(), Error> {
    if !by_owner
        && !context.ask(
        "Remove Beacon Remote?",
        "It stops, deletes the sign-in it saved here, and this computer leaves your device list.",
        "Remove",
        true,
    ) {
        return Ok(());
    }
    context.working(
        "Removing Beacon Remote…",
        "Windows may ask for administrator approval to remove its services.",
    );
    // Remove the separately installed services before losing the identity or cleanup program. Sandbox acceptance must
    // never touch a real system service. Removal from the owner's account needs no approval here: each service removes
    // itself when the server tells it the computer was removed.
    if !context.sandbox && !by_owner {
        let agent = context.install.join("beacon-remote-agent.exe");
        if agent.exists() {
            let mut command = Command::new(agent);
            command.creation_flags(NO_WINDOW);
            if context.silent {
                // Automation cannot answer an administrator prompt; it stops if services are installed.
                command.args(["boot-remove-local", "--silent"]);
            } else {
                // One administrator approval removes every Beacon Remote service of this Windows user (old pairings
                // too) and the certificate trust, so nothing else is asked.
                command.arg("cleanup-local");
            }
            let status = command.status()?;
            if !status.success() {
                // 1223: Windows' own code for a prompt that was not approved.
                return Err(if status.code() == Some(1223) {
                    "Nothing was removed. Try again and choose Yes when Windows asks."
                } else {
                    "Not everything could be removed. Run uninstall again."
                }
                .into());
            }
        }
    }
    if by_owner {
        // From here on a restart, a crash or no network only delays it: the next sign-in carries on.
        set_string(
            context.run_key(),
            REMOVAL_VALUE,
            &format!(
                "\"{}\" --uninstall --removed-by-owner --silent",
                context.install.join(UNINSTALLER).display()
            ),
        )?;
    }
    stop_running(&context.install);
    // While the saved sign-in is still there to prove which computer this is. The sandbox tells nobody.
    let agent = context.install.join(AGENT_FILE);
    let told = by_owner
        || context.sandbox
        || !agent.exists()
        || Command::new(&agent)
            .arg("leave")
            .creation_flags(NO_WINDOW)
            .status()
            .is_ok_and(|status| status.success());
    let left = clean(context, true, by_owner);
    if by_owner {
        let finished = left.is_empty()
            && (!agent.exists()
                || Command::new(&agent)
                    .arg("removal-finish")
                    .creation_flags(NO_WINDOW)
                    .status()
                    .is_ok_and(|status| status.success()));
        if !finished {
            context.say(
                "Beacon Remote is being removed",
                "The owner of this computer removed it in their account. Nobody can connect any more. The last files go when you next sign in to Windows.",
            );
            return Ok(());
        }
    }
    let left = if by_owner {
        clean(context, true, false)
    } else {
        left
    };
    if !left.is_empty() {
        return Err(format!(
            "Some files are still in use: {}. Close Beacon Remote and run uninstall again.",
            left.join(", ")
        )
        .into());
    }
    delete_value(context.run_key(), REMOVAL_VALUE)?;
    remove_own_program(context);
    context.say(
        "Beacon Remote was removed",
        if by_owner {
            "The owner of this computer removed it in their account.\n\nNothing else on this computer was changed."
        } else if told {
            "Nothing else on this computer was changed."
        } else {
            "There was no connection, so remove this computer on the website too."
        },
    );
    Ok(())
}

/// Deletes one file; one that is already gone is fine, and one that is held for a moment is tried again.
fn remove_file(path: &Path) -> io::Result<()> {
    let started = std::time::Instant::now();
    loop {
        match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && started.elapsed() < std::time::Duration::from_secs(5) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

/// Removes what this program added, except the running uninstaller itself, and returns what could not be removed. It can
/// be repeated. `credentials` also deletes the saved sign-in (uninstall only); `to_finish` keeps what the last step of a
/// removal by the owner still needs.
fn clean(context: &Context, credentials: bool, to_finish: bool) -> Vec<String> {
    let mut left = Vec::new();
    let mut check = |path: &Path, result: io::Result<()>| {
        if result.is_err() && path.exists() {
            left.push(path.display().to_string());
        }
    };
    let _ = delete_value(context.run_key(), RUN_VALUE);
    check(&context.shortcut, remove_file(&context.shortcut));
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(context.protocol_key()));
    }
    // A fixed child of the profile's local data folder; never a computed or user-supplied path.
    if credentials
        && !to_finish
        && context
            .credentials
            .file_name()
            .is_some_and(|name| name == "BeaconRemote")
    {
        // Everything but the marker first, so that an interruption here is still recognised as an unfinished removal.
        for name in SAVED {
            let path = context.credentials.join(name);
            check(&path, remove_tree(&path));
        }
        let marker = context.credentials.join(REMOVAL_ORDERED);
        check(&marker, remove_file(&marker));
        let _ = fs::remove_dir(&context.credentials);
        // The started part of a file whose sending was cut off, which nothing can finish any more. Whole files stay.
        for entry in context
            .received
            .iter()
            .flat_map(fs::read_dir)
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_some_and(|name| name == "beaconpart") && path.is_file() {
                check(&path, remove_file(&path));
            }
        }
        // The relay's log, in a folder the person may keep other things in.
        if let Some(local) = context.credentials.parent() {
            let logs = local.join("Beacon Remote");
            // The last four are the crash and error log (crates/remote-core/src/failures.rs).
            for name in [
                "feature-relay.log",
                "errors.log",
                "errors.old.log",
                "errors.new",
                "errors.sending",
            ] {
                let log = logs.join(name);
                check(&log, remove_file(&log));
            }
            let _ = fs::remove_dir(logs);
        }
    }
    let own = env::current_exe().ok();
    for name in OWNED {
        let path = context.install.join(name);
        if own.as_deref() == Some(path.as_path()) || (to_finish && name == AGENT_FILE) {
            continue;
        }
        check(&path, remove_tree(&path));
    }
    for entry in fs::read_dir(&context.install)
        .into_iter()
        .flatten()
        .flatten()
    {
        let set_aside = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(ASIDE)?.strip_suffix(".old"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()));
        if set_aside {
            let _ = fs::remove_file(entry.path());
        }
    }
    left
}

/// One of our own files or folders. A link is removed itself; what it points to is left alone.
fn remove_tree(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(meta) if meta.file_attributes() & REPARSE_POINT != 0 && meta.file_type().is_dir() => {
            fs::remove_dir(path)
        }
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => remove_file(path).or_else(|_| fs::remove_dir(path)),
    }
}

/// Last of all: this program, if it is the installed copy, and the folder when nothing else is in it.
fn remove_own_program(context: &Context) {
    // Until now, so that an uninstall that could not finish can be started again from Apps.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(context.uninstall_key()));
    }
    match env::current_exe() {
        Ok(exe) if exe.starts_with(&context.install) => {
            // Out of the way first (Windows lets a running program be renamed, not deleted): if Beacon Remote is installed
            // again while the last message is still open, only this copy goes. To the temporary folder if possible, so that
            // nothing is left in place even if nobody ever closes that message.
            let name = format!("{ASIDE}{}.old", std::process::id());
            let exe = [env::temp_dir(), context.install.clone()]
                .into_iter()
                .map(|folder| folder.join(&name))
                .find(|aside| fs::rename(&exe, aside).is_ok())
                .unwrap_or(exe);
            // Unknown files are left in place; this only removes an empty folder.
            let _ = fs::remove_dir(&context.install);
            // The running uninstaller cannot delete itself. A detached command waits until this process has really
            // exited (its last message can stay open for days), then deletes it and the folder if it is empty.
            let _ = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    &self_delete_script(std::process::id(), &exe, &context.install),
                ])
                .creation_flags(NO_WINDOW)
                .spawn();
        }
        _ => {
            // Unknown files are left in place; rmdir only removes an empty folder.
            let _ = fs::remove_dir(&context.install);
        }
    }
}

/// Waits for the uninstaller (`pid`) to exit, then removes it and its folder; the folder goes only
/// when empty, so anything else left there stays.
fn self_delete_script(pid: u32, exe: &Path, folder: &Path) -> String {
    let quote = |path: &Path| path.display().to_string().replace('\'', "''");
    format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
         for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath '{exe}'); $i++) {{ \
         Remove-Item -LiteralPath '{exe}' -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 }}; \
         if (-not (Get-ChildItem -LiteralPath '{folder}' -Force -ErrorAction SilentlyContinue)) {{ \
         Remove-Item -LiteralPath '{folder}' -Force -ErrorAction SilentlyContinue }}",
        exe = quote(exe),
        folder = quote(folder)
    )
}

fn stop_running(install: &Path) {
    // Only processes started from the install folder; another copy elsewhere is left alone.
    let script = format!(
        "Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -ne {} -and $_.ExecutablePath -and $_.ExecutablePath.StartsWith('{}\\', [StringComparison]::OrdinalIgnoreCase) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
        std::process::id(),
        install.display().to_string().replace('\'', "''")
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(NO_WINDOW)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(500));
}

fn make_shortcut(link: &Path, target: &Path, folder: &Path) -> Result<(), Error> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Result<(), Error> {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(&HSTRING::from(target.as_os_str()))?;
            shell.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
            shell.SetDescription(&HSTRING::from("Beacon Remote"))?;
            shell.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
            let file: IPersistFile = shell.cast()?;
            file.Save(&HSTRING::from(link.as_os_str()), true)?;
            Ok(())
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

fn register(context: &Context, host: &Path, uninstaller: &Path) -> Result<(), Error> {
    let key = context.uninstall_key();
    set_string(key, "DisplayName", "Beacon Remote")?;
    set_string(key, "DisplayVersion", &display_version(&unpack(MANIFEST)?))?;
    set_string(key, "Publisher", "Beacon")?;
    set_string(
        key,
        "InstallLocation",
        &context.install.display().to_string(),
    )?;
    set_string(key, "DisplayIcon", &host.display().to_string())?;
    set_string(
        key,
        "UninstallString",
        &format!("\"{}\" --uninstall", uninstaller.display()),
    )?;
    // Tells the host that this uninstaller ends a removal by the owner with `removal-finish` (ADR 0081).
    set_string(key, "BeaconRemovalStep", "1")?;
    set_dword(key, "NoModify", 1)?;
    set_dword(key, "NoRepair", 1)?;
    let size: u64 = [AGENT.len(), HOST.len(), SESSION.len()]
        .iter()
        .map(|length| *length as u64)
        .sum();
    set_dword(key, "EstimatedSize", (size / 1024) as u32)?;
    Ok(())
}

/// `beaconremote:` links open the host with the link, which only fills in the pairing form: the person still sees the
/// server it names and selects Pair. Per user (HKCU), removed on uninstall.
fn register_links(context: &Context, host: &Path) -> Result<(), Error> {
    let key = context.protocol_key();
    set_string(key, "", "URL:Beacon Remote pairing link")?;
    set_string(key, "URL Protocol", "")?;
    set_string(
        &format!("{key}\\DefaultIcon"),
        "",
        &format!("\"{}\",0", host.display()),
    )?;
    set_string(
        &format!("{key}\\shell\\open\\command"),
        "",
        &format!("\"{}\" \"%1\"", host.display()),
    )?;
    Ok(())
}

fn open_for_write(path: &str) -> Result<HKEY, Error> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
    }
    Ok(key)
}

fn set_string(path: &str, name: &str, value: &str) -> Result<(), Error> {
    let key = open_for_write(path)?;
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let result = unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&bytes)) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    result.ok().map_err(|error| io::Error::other(error).into())
}

fn set_dword(path: &str, name: &str, value: u32) -> Result<(), Error> {
    let key = open_for_write(path)?;
    let result = unsafe {
        RegSetValueExW(
            key,
            &HSTRING::from(name),
            None,
            REG_DWORD,
            Some(&value.to_le_bytes()),
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    result.ok().map_err(|error| io::Error::other(error).into())
}

fn delete_value(path: &str, name: &str) -> Result<(), Error> {
    let mut key = HKEY::default();
    unsafe {
        const MISSING: u32 = 2;
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if opened.0 == MISSING {
            return Ok(());
        }
        opened.ok()?;
        let result = RegDeleteValueW(key, &HSTRING::from(name));
        let _ = RegCloseKey(key);
        if result.0 != MISSING {
            result.ok()?;
        }
    }
    Ok(())
}

fn autostart_value(context: &Context) -> Option<()> {
    let mut key = HKEY::default();
    unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(context.run_key()),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        )
        .ok()
        .ok()?;
        let found =
            RegQueryValueExW(key, &HSTRING::from(RUN_VALUE), None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        found.then_some(())
    }
}

#[cfg(test)]
mod self_delete_tests {
    use super::self_delete_script;
    use std::path::Path;

    #[test]
    fn the_leftover_uninstaller_is_deleted_only_after_it_exits_and_never_recursively() {
        let script = self_delete_script(
            4242,
            Path::new(
                r"C:\Users\o'neil\AppData\Local\Programs\Beacon Remote\Uninstall Beacon Remote.exe",
            ),
            Path::new(r"C:\Users\o'neil\AppData\Local\Programs\Beacon Remote"),
        );
        assert!(script.starts_with("Wait-Process -Id 4242 "));
        assert!(script.contains(
            r"'C:\Users\o''neil\AppData\Local\Programs\Beacon Remote\Uninstall Beacon Remote.exe'"
        ));
        assert!(!script.to_lowercase().contains("-recurse"));
        // The folder goes only when nothing is left in it.
        assert!(script.contains("if (-not (Get-ChildItem -LiteralPath"));
    }
}
