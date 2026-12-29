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
use crate::inventory::{final_paths, staged_commit, EXTRA, LOGS, SAVED};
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
    // Started from the program's own folder, this and every program it starts would hold that folder open, and removing
    // Beacon Remote would leave it behind, empty.
    let _ = env::set_current_dir(env::temp_dir());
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
    let context = match Context::new(silent || (uninstall && by_owner)) {
        Ok(context) => context,
        Err(error) => {
            if silent {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return fail(None, &error);
        }
    };
    // Serialize setup and removal for this profile. Windows releases the handle on process exit.
    let _guard = match setup_guard(&context.install) {
        Ok(guard) => guard,
        Err(error) => {
            fail(Some(&context), &error);
            return;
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

fn setup_guard(path: &Path) -> Result<std::os::windows::io::OwnedHandle, Error> {
    use sha2::{Digest, Sha256};
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    let hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let name = HSTRING::from(format!(r"Local\BeaconRemoteSetup-{hash:?}"));
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let status = unsafe { GetLastError() };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    let guard = unsafe { OwnedHandle::from_raw_handle(handle) };
    if status == ERROR_ALREADY_EXISTS {
        return Err("Another setup or removal is running".into());
    }
    Ok(guard)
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

/// The account's code in the program's file name, `BeaconRemoteSetup-AB3K-9PQ2.exe` (ADR 0107), tolerating the " (1)" a
/// browser may add. A release's own name has no dash there.
fn code_from_name(path: &Path) -> Option<String> {
    let rest = path
        .file_stem()?
        .to_str()?
        .strip_prefix("BeaconRemoteSetup-")?;
    let code = rest.get(..9)?;
    let after = &rest[9..];
    (code.bytes().enumerate().all(|(at, byte)| {
        if at == 4 {
            byte == b'-'
        } else {
            byte.is_ascii_uppercase() || byte.is_ascii_digit()
        }
    }) && (after.is_empty() || after.starts_with(" (")))
    .then(|| code.to_owned())
}

/// No folder, or an empty one: nothing is installed there.
fn nothing_in(folder: &Path) -> bool {
    fs::read_dir(folder).map_or_else(
        |error| error.kind() == io::ErrorKind::NotFound,
        |mut entries| entries.next().is_none(),
    )
}

fn add(context: &Context) -> Result<(), Error> {
    if AGENT.is_empty() || HOST.is_empty() || SESSION.is_empty() {
        return Err("This is a development stub without the Beacon Remote programs inside.".into());
    }
    let fresh = nothing_in(&context.install);
    let update = !fresh
        && context.credentials.join("identity.dpapi").exists()
        && !context.credentials.join(REMOVAL_ORDERED).exists();
    let code = env::current_exe()
        .ok()
        .and_then(|exe| code_from_name(&exe))
        .filter(|_| !update);
    let joins = code.as_ref().map(|code| {
        format!(
            "This computer joins the account that made the code {code}. Not yours? Choose Cancel.\n\nIt is installed for \
             this Windows account and starts when you sign in to Windows."
        )
    });
    let (title, body, accept, working) = if let Some(joins) = &joins {
        (
            "Install and add this computer?",
            joins.as_str(),
            "Install and add",
            "Installing Beacon Remote…",
        )
    } else if update {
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
        for name in [
            "identity.dpapi",
            "access.dpapi",
            "browsers.dpapi",
            REMOVAL_ORDERED,
        ] {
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
        let mut host = Command::new(context.install.join("beacon-remote-host.exe"));
        host.arg("--first-run").current_dir(&context.install);
        // Agreed to above. Not an argument: a `beaconremote:` link must never be able to say the same (ADR 0107).
        if let Some(code) = &code {
            host.env("BEACON_SETUP_CODE", code);
        }
        let host = host.spawn()?;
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

// Never take another installation's startup command or protocol registration.
fn check_registration(key: &str, name: &str, expected: &str, optional: bool) -> Result<(), Error> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut value = vec![0u16; 32768];
    let mut size = (value.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if optional && status == 2 {
        return Ok(());
    }
    if status != 0 || value.get(..size as usize / 2) != Some(wide(expected).as_slice()) {
        return Err("Installation registration changed".into());
    }
    Ok(())
}

fn shortcut_digest(path: &Path) -> Result<String, Error> {
    use sha2::{Digest, Sha256};
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err("Unexpected shortcut".into());
    }
    Ok(Sha256::digest(fs::read(path)?)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn check_installation(context: &Context) -> Result<(), Error> {
    if context.shortcut.try_exists()? {
        check_registration(
            context.uninstall_key(),
            "BeaconShortcutHash",
            &shortcut_digest(&context.shortcut)?,
            false,
        )?;
    }
    let host = context.install.join("beacon-remote-host.exe");
    check_registration(
        context.uninstall_key(),
        "InstallLocation",
        &context.install.display().to_string(),
        false,
    )?;
    check_registration(
        context.run_key(),
        RUN_VALUE,
        &format!("\"{}\" --background", host.display()),
        true,
    )?;
    check_registration(
        &format!(r"{}\shell\open\command", context.protocol_key()),
        "",
        &format!("\"{}\" \"%1\"", host.display()),
        true,
    )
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
    let agent = context.install.join(AGENT_FILE);
    let mut pairing = None;
    let mut identity_guard = None;
    if by_owner {
        if env::current_exe()? != context.install.join(UNINSTALLER) || !agent.is_file() {
            return Err("Installed removal programs missing".into());
        }
        plain_folder(&context.install)?;
        check_installation(context)?;
        for folder in [
            Some(&context.credentials),
            context.received.as_ref(),
            context
                .credentials
                .parent()
                .map(|p| p.join("Beacon Remote"))
                .as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if folder.try_exists()? {
                plain_folder(folder)?;
            }
        }
        if !context.sandbox {
            plain_folder(&context.credentials)?;
            use std::os::windows::fs::OpenOptionsExt;
            let identity = context.credentials.join("identity.dpapi");
            identity_guard = Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(&identity)?,
            );
            pairing = Some(fs::read(identity)?);
            if !Command::new(&agent)
                .arg("removal-check")
                .creation_flags(NO_WINDOW)
                .status()?
                .success()
            {
                return Err("Removal order could not be verified".into());
            }
            powershell()?.arg(include_str!("removing.ps1")).spawn()?;
        }
        // Retry while the signed pairing and installed agent remain available.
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
    if let Some(original) = &pairing {
        if &fs::read(context.credentials.join("identity.dpapi"))? != original {
            return Err("Pairing changed".into());
        }
    }
    // While the saved sign-in is still there to prove which computer this is. The sandbox tells nobody.
    let told = by_owner
        || context.sandbox
        || !agent.exists()
        || Command::new(&agent)
            .arg("leave")
            .creation_flags(NO_WINDOW)
            .status()
            .is_ok_and(|status| status.success());
    let left = clean(context, true, by_owner);
    let mut envelope = serde_json::Value::Null;
    let left = if by_owner {
        if !left.is_empty() {
            return Err("Cleanup incomplete".into());
        }
        if let Some(original) = pairing {
            let output = Command::new(&agent)
                .arg("removal-prepare")
                .creation_flags(NO_WINDOW)
                .output()?;
            if !output.status.success()
                || fs::read(context.credentials.join("identity.dpapi"))? != original
            {
                return Err("Removal pending or pairing changed".into());
            }
            envelope = serde_json::from_slice(&output.stdout)?;
            if envelope["receipt"]["stage"] != "verified"
                || envelope["receipt"]["machineId"]
                    != fs::read_to_string(context.credentials.join(REMOVAL_ORDERED))?
            {
                return Err("No matching removal receipt".into());
            }
        }
        check_installation(context)?;
        drop(identity_guard);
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
    if by_owner {
        return finish_owner(context, envelope);
    }
    delete_value(context.run_key(), REMOVAL_VALUE)?;
    remove_own_program(context);
    context.say(
        "Beacon Remote was removed",
        if told {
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
    if delete_value(context.run_key(), RUN_VALUE).is_err() {
        left.push(RUN_VALUE.to_owned());
    }
    if delete_registration(context.protocol_key()).is_err() {
        left.push(context.protocol_key().to_owned());
    }
    if credentials {
        if let Some(folder) = context.received.as_ref() {
            match fs::read_dir(folder) {
                Ok(mut entries) => {
                    if entries.any(|entry| entry.is_err()) {
                        left.push(folder.display().to_string());
                    }
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    left.push(folder.display().to_string())
                }
                _ => {}
            }
        }
    }
    let mut check = |path: &Path, result: io::Result<()>| {
        if result.is_err()
            || !matches!(fs::symlink_metadata(path),Err(e) if e.kind()==io::ErrorKind::NotFound)
        {
            left.push(path.display().to_string());
        }
    };
    check(&context.shortcut, remove_file(&context.shortcut));
    // A fixed child of the profile's local data folder; never a computed or user-supplied path.
    if credentials
        && context
            .credentials
            .file_name()
            .is_some_and(|name| name == "BeaconRemote")
    {
        // Everything but the marker first, so that an interruption here is still recognised as an unfinished removal.
        for name in SAVED {
            if matches!(*name, "identity.dpapi" | "removal.server") {
                continue;
            }
            let path = context.credentials.join(name);
            check(
                &path,
                if *name == "updates" {
                    remove_updates(&path)
                } else {
                    remove_file(&path)
                },
            );
        }
        // The started part of a file whose sending was cut off, which nothing can finish any more. Whole files stay.
        for entry in context
            .received
            .iter()
            .flat_map(fs::read_dir)
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if entry
                .file_name()
                .to_str()
                .is_some_and(crate::partial_name::is_partial)
            {
                check(&path, remove_file(&path));
            }
        }
        // The relay's log, in a folder the person may keep other things in.
        if let Some(local) = context.credentials.parent() {
            let logs = local.join("Beacon Remote");
            for name in LOGS {
                let log = logs.join(name);
                check(&log, remove_file(&log));
            }
            let _ = fs::remove_dir(logs);
        }
    }
    let own = env::current_exe().ok();
    for name in OWNED.into_iter().chain(EXTRA) {
        let path = context.install.join(name);
        if own.as_deref() == Some(path.as_path()) || (credentials && name == AGENT_FILE) {
            continue;
        }
        check(
            &path,
            if name == "previous" {
                remove_payload(&path)
            } else {
                remove_file(&path)
            },
        );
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
            check(&entry.path(), remove_file(&entry.path()));
        }
    }
    // Preserve the retry authority until the disposable payload is gone.
    if credentials && !to_finish && left.is_empty() {
        for path in [
            context.credentials.join("identity.dpapi"),
            context.credentials.join("removal.server"),
            context.credentials.join(REMOVAL_ORDERED),
            context.install.join(AGENT_FILE),
        ] {
            if remove_file(&path).is_err() || path.try_exists().unwrap_or(true) {
                left.push(path.display().to_string());
                break;
            }
        }
        let _ = fs::remove_dir(&context.credentials);
    }
    left
}

fn plain_folder(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("Unexpected directory or reparse point"));
    }
    Ok(())
}

fn remove_payload(path: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    plain_folder(path)?;
    for file in [
        AGENT_FILE,
        "beacon-remote-session.exe",
        "beacon-remote-host.exe",
        "manifest.json",
        "Uninstall.ps1",
        "package.zip",
    ] {
        remove_file(&path.join(file))?;
    }
    fs::remove_dir(path)
}

fn remove_updates(path: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    plain_folder(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if staged_commit(&name) {
            remove_payload(&entry.path())?;
        }
    }
    fs::remove_dir(path)
}

fn delete_registration(key: &str) -> Result<(), Error> {
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
    if status.0 != 2 {
        status.ok()?;
    }
    Ok(())
}

fn powershell() -> io::Result<Command> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    let system = PathBuf::from(String::from_utf16(&buf[..n]).map_err(io::Error::other)?);
    let mut cmd = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.creation_flags(NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command"]);
    Ok(cmd)
}

fn finish_owner(context: &Context, envelope: serde_json::Value) -> Result<(), Error> {
    use std::{io::Write, process::Stdio};
    let exe = env::current_exe()?;
    let aside = context
        .install
        .join(format!("{ASIDE}{}.old", std::process::id()));
    if exe != context.install.join(UNINSTALLER) || aside.try_exists()? {
        return Err("Uninstaller changed".into());
    }
    let input = serde_json::to_vec(&serde_json::json!({
        "pid":std::process::id(),"aside":aside,"folder":context.install,"envelope":envelope,
        "paths":final_paths(&context.install,&context.credentials,&context.shortcut),
        "run":context.run_key(),"values":[RUN_VALUE,REMOVAL_VALUE],
        "registrations":[context.uninstall_key(),context.protocol_key()],"sandbox":context.sandbox
    }))?;
    let mut child = powershell()?
        .arg(include_str!("finish-owner.ps1"))
        .stdin(Stdio::piped())
        .spawn()?;
    delete_value(context.run_key(), REMOVAL_VALUE)?;
    delete_registration(context.uninstall_key())?;
    fs::rename(exe, aside)?;
    child
        .stdin
        .take()
        .ok_or("Missing cleanup pipe")?
        .write_all(&input)?;
    Ok(())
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
        "Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -ne {} -and $_.ExecutablePath -and [IO.Path]::GetDirectoryName($_.ExecutablePath) -eq '{}' -and $_.Name -in 'beacon-remote-agent.exe','beacon-remote-session.exe','beacon-remote-host.exe' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
        std::process::id(),
        install.display().to_string().replace('\'', "''")
    );
    let _ = powershell().and_then(|mut cmd| cmd.arg(script).status());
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
    // Keep the legacy flag for old hosts and advertise the new finalizer separately.
    set_string(
        key,
        "BeaconShortcutHash",
        &shortcut_digest(&context.shortcut)?,
    )?;
    set_string(key, "BeaconReceiptVersion", "2")?;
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
    fn a_folder_left_over_empty_is_a_new_install() {
        let folder =
            std::env::temp_dir().join(format!("beacon-setup-empty-{}", std::process::id()));
        assert!(super::nothing_in(&folder));
        std::fs::create_dir(&folder).unwrap();
        assert!(super::nothing_in(&folder));
        std::fs::write(folder.join("beacon-remote-host.exe"), b"x").unwrap();
        assert!(!super::nothing_in(&folder));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_code_comes_from_the_name_and_a_release_name_has_none() {
        let code = |name: &str| super::code_from_name(Path::new(name));
        for name in [
            r"C:\Users\x\Downloads\BeaconRemoteSetup-AB3K-9PQ2.exe",
            "BeaconRemoteSetup-AB3K-9PQ2 (1).exe",
        ] {
            assert_eq!(code(name).as_deref(), Some("AB3K-9PQ2"), "{name}");
        }
        for name in [
            "BeaconRemoteSetup-33cd99ff-signin-media.exe",
            "BeaconRemoteSetup-AB3K-9PQ2X.exe",
            "BeaconRemoteSetup-ab3k-9pq2.exe",
            "BeaconRemoteSetup-AB3K-.exe",
            "BeaconRemoteSetup-éééé-9PQ2.exe",
            "BeaconRemoteSetup.exe",
            "AB3K-9PQ2.exe",
        ] {
            assert_eq!(code(name), None, "{name}");
        }
    }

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
