//! Copies straight from one of the owner's computers to another (ADR 0119): keeps the orders, meets the other computer
//! at the server, and runs one attempt after another in the session program until a copy is done or over.
//!
//! An order comes from the owner's page over a proven connection, never from the server, which learns two computers and
//! a number and nothing else. Only the session program touches the file; only this one holds the computer's key.
use crate::{credentials, HostError};
use base64::{engine::general_purpose::STANDARD, Engine};
use beacon_remote_core::peer_identity as identity;
use beacon_remote_session::ui_protocol::CopyAsk;
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Going at once, and all that are not over.
const RUNNING: usize = 4;
const WAITING: usize = 32;
/// The most a page is told of at once.
const SHOWN: usize = 64;
const LASTS_MS: u64 = 24 * 60 * 60 * 1000;
/// After it arrived, the receiver still answers a sender that did not hear so.
const ANSWERS_MS: u64 = 10 * 60 * 1000;
/// A line from the session program: a whole connection description fits.
const LINE: u64 = 32 * 1024;

/// What the owner's page asks of this computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub link: String,
    pub sends: bool,
    /// The other computer, and its key as it said it itself over its own connection to that page.
    pub other: String,
    pub other_key: String,
    /// The file or folder, or the folder it goes into.
    pub path: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    order: Order,
    until: u64,
    #[serde(default)]
    mark: Option<String>,
    /// What the sender calls it, until it is here under its own name.
    #[serde(default)]
    named: Option<String>,
    #[serde(default)]
    finished: Option<String>,
    #[serde(default)]
    ended: Option<String>,
}
impl Saved {
    fn over(&self) -> bool {
        self.finished.is_some() || self.ended.is_some()
    }
}

/// What the page and the window show of one copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub link: String,
    pub sends: bool,
    pub other: String,
    /// "waiting", "copying", "done", or why it ended.
    pub state: String,
    pub name: String,
    pub sent: u64,
    pub size: u64,
    /// It goes over the relay, because the two cannot reach each other.
    pub relayed: bool,
}

struct Entry {
    saved: Mutex<Saved>,
    stop: AtomicBool,
    copying: AtomicBool,
    relayed: AtomicBool,
    sent: AtomicU64,
    size: AtomicU64,
}
impl Entry {
    fn new(saved: Saved) -> Arc<Self> {
        Arc::new(Self {
            saved: Mutex::new(saved),
            stop: AtomicBool::new(false),
            copying: AtomicBool::new(false),
            relayed: AtomicBool::new(false),
            sent: AtomicU64::new(0),
            size: AtomicU64::new(0),
        })
    }
    fn saved(&self) -> Saved {
        lock(&self.saved).clone()
    }
}

struct Here {
    machine: String,
    server: reqwest::Url,
    key: SigningKey,
    http: reqwest::blocking::Client,
    path: PathBuf,
    entries: Mutex<Vec<Arc<Entry>>>,
    running: AtomicUsize,
    cancel: Arc<AtomicBool>,
}
static HERE: OnceLock<Mutex<Option<Arc<Here>>>> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
fn here() -> Option<Arc<Here>> {
    lock(HERE.get_or_init(|| Mutex::new(None))).clone()
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// Carries on with the orders of this pairing. Others are forgotten.
pub(crate) fn watch(
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
    cancel: Arc<AtomicBool>,
) -> Result<(), HostError> {
    let path = crate::state_path()?.with_file_name("copies.dpapi");
    let saved = read(&path, machine).unwrap_or_default();
    let now = now_ms();
    let entries: Vec<_> = saved
        .into_iter()
        .filter(|saved| saved.until > now)
        .map(Entry::new)
        .collect();
    let here = Arc::new(Here {
        machine: machine.to_owned(),
        server: server.clone(),
        key: key.clone(),
        http: reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
        path,
        entries: Mutex::new(entries.clone()),
        running: AtomicUsize::new(0),
        cancel,
    });
    *lock(HERE.get_or_init(|| Mutex::new(None))) = Some(here.clone());
    for entry in entries {
        here.start(entry);
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Store {
    machine: String,
    orders: Vec<Saved>,
}
fn read(path: &Path, machine: &str) -> Option<Vec<Saved>> {
    let store: Store =
        serde_json::from_slice(&credentials::unprotect(&fs::read(path).ok()?).ok()?).ok()?;
    (store.machine == machine).then_some(store.orders)
}

/// The answer to the owner's page, for the session program to pass on.
pub(crate) fn answer(ask: CopyAsk) -> Value {
    let refused = |reason: &str| json!({"type": "refused", "reason": reason});
    let Some(here) = here() else {
        return refused("copies-off");
    };
    match ask {
        CopyAsk::List => {}
        CopyAsk::Stop { link } => stop(&link),
        CopyAsk::Take {
            link,
            sends,
            other,
            other_key,
            path,
        } => {
            let order = Order {
                link,
                sends,
                other,
                other_key,
                path,
            };
            if let Err(reason) = take(order) {
                return refused(reason);
            }
        }
    }
    json!({
        "type": "copies", "on": crate::local_access().copies, "machine": here.machine,
        "key": identity::public_key_text(&here.key), "copies": list(),
    })
}

fn check(order: &Order, machine: &str) -> Result<(), &'static str> {
    let number = |text: &str| {
        uuid::Uuid::parse_str(text).is_ok_and(|id| id.hyphenated().to_string() == text)
    };
    if !number(&order.link)
        || !number(&order.other)
        || order.other == machine
        || identity::public_key(&order.other_key).is_err()
        || !order.path.is_absolute()
    {
        return Err("order");
    }
    let meta = fs::metadata(&order.path).map_err(|_| "source")?;
    match (order.sends, meta.is_file(), meta.is_dir()) {
        (true, true, _) | (_, _, true) => Ok(()),
        _ => Err("source"),
    }
}

/// Takes an order. The caller has made sure that it comes from the owner's own page, that this page may use files
/// here, and that the path lies inside what it may see.
pub fn take(order: Order) -> Result<(), &'static str> {
    let here = here().ok_or("copies-off")?;
    if !crate::local_access().copies {
        return Err("copies-off");
    }
    check(&order, &here.machine)?;
    let entry = {
        let mut entries = lock(&here.entries);
        // Those that are over leave when their time is up, or when there are too many to show.
        let now = now_ms();
        entries.retain(|entry| {
            let saved = entry.saved();
            !(saved.over() && saved.until <= now)
        });
        while entries.len() >= SHOWN {
            let Some(at) = entries.iter().position(|entry| entry.saved().over()) else {
                break;
            };
            entries.remove(at);
        }
        let going = entries.iter().filter(|entry| !entry.saved().over()).count();
        if let Some(known) = entries
            .iter()
            .map(|entry| entry.saved().order)
            .find(|known| known.link == order.link)
        {
            // Told twice, by two views of the same browser, it is still one copy.
            return if known == order { Ok(()) } else { Err("order") };
        }
        if going >= WAITING {
            return Err("copies-full");
        }
        let entry = Entry::new(Saved {
            named: None,
            order,
            until: now_ms() + LASTS_MS,
            mark: None,
            finished: None,
            ended: None,
        });
        entries.push(entry.clone());
        entry
    };
    here.keep();
    here.start(entry);
    Ok(())
}

/// Stops one copy, or takes one that is over off the list.
pub fn stop(link: &str) {
    let Some(here) = here() else { return };
    let mut entries = lock(&here.entries);
    entries.retain(|entry| {
        let saved = entry.saved();
        if saved.order.link != link {
            return true;
        }
        entry.stop.store(true, Ordering::Release);
        !saved.over()
    });
    drop(entries);
    here.keep();
}

/// Stops everything: the computer was let go, or nobody is known here any more.
pub fn stop_all() {
    for copy in list() {
        stop(&copy.link);
    }
}

/// How many are not over.
pub fn going() -> usize {
    here().map_or(0, |here| {
        lock(&here.entries)
            .iter()
            .filter(|entry| !entry.saved().over())
            .count()
    })
}

pub fn list() -> Vec<Shown> {
    let Some(here) = here() else {
        return Vec::new();
    };
    let entries = lock(&here.entries).clone();
    entries
        .iter()
        .map(|entry| {
            let saved = entry.saved();
            let copying = entry.copying.load(Ordering::Acquire);
            Shown {
                state: match (&saved.finished, &saved.ended) {
                    (Some(_), _) => "done".into(),
                    (None, Some(reason)) => reason.clone(),
                    _ if copying => "copying".into(),
                    _ => "waiting".into(),
                },
                name: beacon_remote_session::ui_protocol::clean(
                    &saved.finished.clone().unwrap_or_else(|| {
                        if saved.order.sends {
                            saved
                                .order
                                .path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        } else {
                            saved.named.clone().unwrap_or_default()
                        }
                    }),
                    120,
                ),
                link: saved.order.link,
                other: saved.order.other,
                sends: saved.order.sends,
                sent: entry.sent.load(Ordering::Relaxed),
                size: entry.size.load(Ordering::Relaxed),
                relayed: copying && entry.relayed.load(Ordering::Relaxed),
            }
        })
        .collect()
}

/// How one attempt went.
#[derive(Debug, PartialEq, Eq)]
enum Went {
    Done(String),
    Ended(String),
    Again,
    /// The other computer was not there, or shows only what this one is through with.
    Alone,
    /// The other side began again: so does this one, at once.
    Anew,
}

/// From the session program, one a line.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Said {
    Say { text: String },
    Mark { mark: String },
    Named { name: String, size: u64 },
    Progress { sent: u64, size: u64 },
    Way { relayed: bool },
    Kept { name: String },
    Done { name: String },
    Ended { reason: String },
    Again,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Met {
    visit: Option<String>,
    messages: Vec<String>,
    ice_servers: Vec<Value>,
}
enum Visit {
    Met(Met),
    /// One of the two computers is not the owner's any more.
    Gone,
    Failed,
}

/// The relay servers the server offered for a copy, kept only when this computer takes connections from beyond its own
/// network. The session program keeps the same rule from the order's `homeOnly`.
fn relay_servers(offered: Vec<Value>, home_only: bool) -> Vec<Value> {
    if home_only {
        Vec::new()
    } else {
        offered
    }
}

/// Where this side is in its conversation with the other.
struct Talk {
    visit: String,
    said: Vec<String>,
    delivered: usize,
    of: Option<String>,
    heard: usize,
}
impl Talk {
    /// `through`: the other side's visit of the last attempt, and how much of it was heard.
    fn new(through: Option<(String, usize)>) -> Self {
        let (of, heard) = through.map_or((None, 0), |(visit, heard)| (Some(visit), heard));
        Self {
            visit: uuid::Uuid::new_v4().to_string(),
            said: Vec::new(),
            delivered: 0,
            of,
            heard,
        }
    }
    /// Whether the other side is there with something new. Two that failed would otherwise each answer what the other
    /// left behind, give up, and never meet.
    fn meets(&mut self, met: &Met) -> bool {
        if met.visit.is_some() && met.visit != self.of {
            return true;
        }
        if met.visit.is_none() {
            // Nobody there: the server holds the next question until somebody is.
            self.of = None;
            self.heard = 0;
        }
        self.heard += met.messages.len();
        false
    }
    /// The other side began again. Nothing was heard from it before: this side's words still hold for it.
    fn adopts(&mut self, met: &Met) -> bool {
        let still_good = self.heard == 0 && met.visit.is_some();
        if still_good {
            self.of.clone_from(&met.visit);
        }
        still_good
    }
}

/// The program and its lifetime: gone with this value.
struct Program {
    child: Child,
    #[cfg(windows)]
    _job: crate::helper_lifetime::Job,
}
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Here {
    fn keep(&self) {
        let store = Store {
            machine: self.machine.clone(),
            orders: lock(&self.entries)
                .iter()
                .map(|entry| entry.saved())
                .collect(),
        };
        let write = || -> Result<(), HostError> {
            let protected = credentials::protect(&serde_json::to_vec(&store)?)?;
            let temporary = self.path.with_extension("tmp");
            fs::write(&temporary, protected)?;
            fs::rename(temporary, &self.path)?;
            Ok(())
        };
        if write().is_err() {
            println!("The list of copies could not be saved.");
        }
    }

    fn start(self: &Arc<Self>, entry: Arc<Entry>) {
        let here = self.clone();
        thread::spawn(move || here.follow(&entry));
    }

    /// One order, from now until it is over.
    fn follow(&self, entry: &Arc<Entry>) {
        let mut rest = Duration::from_secs(2);
        let mut talk = Talk::new(None);
        while !self.cancel.load(Ordering::Acquire) {
            let saved = entry.saved();
            if saved.ended.is_some() {
                return;
            }
            let reason = if entry.stop.load(Ordering::Acquire) {
                Some("stopped")
            } else if now_ms() >= saved.until {
                Some("late")
            } else if !crate::local_access().copies {
                Some("off")
            } else {
                None
            };
            if let Some(reason) = reason {
                if saved.finished.is_none() {
                    self.over(entry, reason);
                    self.discard(entry);
                }
                return;
            }
            let began = Instant::now();
            let went = self.attempt(entry, &mut talk);
            if went != Went::Alone {
                let through = talk.of.take().map(|visit| (visit, talk.heard));
                talk = Talk::new(through);
            }
            match went {
                Went::Done(name) => {
                    self.arrived(entry, name);
                    if saved.order.sends {
                        return;
                    }
                }
                Went::Ended(reason) => {
                    self.over(entry, &reason);
                    return;
                }
                Went::Alone | Went::Anew => rest = Duration::from_secs(2),
                Went::Again => {
                    // One that ran for a while was going well: it need not wait long.
                    if began.elapsed() > Duration::from_secs(60) {
                        rest = Duration::from_secs(2);
                    }
                    self.pause(entry, rest);
                    rest = (rest * 2).min(Duration::from_secs(30));
                }
            }
        }
    }

    fn arrived(&self, entry: &Entry, name: String) {
        let order = {
            let mut saved = lock(&entry.saved);
            if saved.finished.is_some() {
                return;
            }
            saved.finished = Some(name);
            saved.until = now_ms() + ANSWERS_MS;
            saved.order.clone()
        };
        self.keep();
        self.tell_end(&order, None);
    }

    fn pause(&self, entry: &Entry, rest: Duration) {
        let until = Instant::now() + rest;
        while Instant::now() < until
            && !self.cancel.load(Ordering::Acquire)
            && !entry.stop.load(Ordering::Acquire)
        {
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn over(&self, entry: &Entry, reason: &str) {
        lock(&entry.saved).ended = Some(reason.chars().take(16).collect());
        self.keep();
        self.tell_end(&entry.saved().order, Some(reason));
    }

    /// The bell and the phone hear how it ended, from one of the two computers: the one that has the file now, or the
    /// sender when only that one knows why. Nothing depends on it, so a server that is away is not asked again.
    fn tell_end(&self, order: &Order, ended: Option<&str>) {
        let sender_knows = matches!(ended, Some("changed" | "source"));
        if matches!(ended, Some("stopped" | "off")) || order.sends != sender_knows {
            return;
        }
        let Ok(url) = self.server.join("/api/agent/link/end") else {
            return;
        };
        let (nonce, timestamp) = (uuid::Uuid::new_v4().to_string(), now_ms());
        let message = format!(
            "beacon-remote:device-link-end:v1\n{}\n{timestamp}\n{nonce}\n{}\n{}\n{}",
            self.machine,
            order.link,
            order.other,
            if ended.is_none() { "done" } else { "stopped" }
        );
        let _ = self
            .http
            .post(url)
            .json(&json!({
                "version": 1, "machineId": self.machine, "timestamp": timestamp, "nonce": nonce,
                "link": order.link, "other": order.other, "done": ended.is_none(),
                "signature": STANDARD.encode(self.key.sign(message.as_bytes()).to_bytes()),
            }))
            .send();
    }

    fn visit(&self, order: &Order, talk: &mut Talk, wait: u64) -> Visit {
        let say: Vec<String> = talk.said[talk.delivered..]
            .iter()
            .take(16)
            .cloned()
            .collect();
        let nonce = uuid::Uuid::new_v4().to_string();
        let timestamp = now_ms();
        let digest: String = Sha256::digest(say.join("\n").as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let message = format!(
            "beacon-remote:device-link:v1\n{}\n{timestamp}\n{nonce}\n{}\n{}\n{}\n{}\n{digest}\n{}\n{}",
            self.machine,
            order.link,
            order.other,
            talk.visit,
            talk.delivered,
            talk.of.as_deref().unwrap_or("none"),
            talk.heard
        );
        let Ok(url) = self.server.join("/api/agent/link") else {
            return Visit::Failed;
        };
        let response = self
            .http
            .post(url)
            .json(&json!({
                "version": 1, "machineId": self.machine, "timestamp": timestamp, "nonce": nonce,
                "link": order.link, "other": order.other, "visit": talk.visit,
                "said": talk.delivered, "say": say, "of": talk.of, "heard": talk.heard, "waitMillis": wait,
                "signature": STANDARD.encode(self.key.sign(message.as_bytes()).to_bytes()),
            }))
            .send();
        let Ok(response) = response else {
            return Visit::Failed;
        };
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Visit::Gone;
        }
        if !response.status().is_success() {
            return Visit::Failed;
        }
        let mut body = Vec::new();
        if response
            .take(2 * 1024 * 1024)
            .read_to_end(&mut body)
            .is_err()
        {
            return Visit::Failed;
        }
        let Ok(met) = serde_json::from_slice::<Met>(&body) else {
            return Visit::Failed;
        };
        talk.delivered += say.len();
        Visit::Met(met)
    }

    fn attempt(&self, entry: &Arc<Entry>, talk: &mut Talk) -> Went {
        let order = entry.saved().order;
        // Waiting costs one held request; the program starts only once the other computer is there.
        let met = match self.visit(&order, talk, 10_000) {
            Visit::Met(met) if talk.meets(&met) => met,
            Visit::Met(_) => return Went::Alone,
            Visit::Gone => return Went::Ended("removed".into()),
            Visit::Failed => return Went::Again,
        };
        if self
            .running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |running| {
                (running < RUNNING).then_some(running + 1)
            })
            .is_err()
        {
            return Went::Again;
        }
        let went = self.run(entry, &order, talk, met).unwrap_or(Went::Again);
        entry.copying.store(false, Ordering::Release);
        self.running.fetch_sub(1, Ordering::AcqRel);
        went
    }

    fn program(&self, first: &Value) -> Result<Program, HostError> {
        let helper = std::env::current_exe()?
            .parent()
            .ok_or("Program folder missing")?
            .join(format!(
                "beacon-remote-session{}",
                std::env::consts::EXE_SUFFIX
            ));
        #[allow(unused_mut)]
        let mut command = Command::new(helper);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        #[cfg(windows)]
        let job = crate::helper_lifetime::Job::new()?;
        let child = command
            .arg("copy")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        #[cfg(windows)]
        let assigned = job.assign(&child);
        let mut program = Program {
            child,
            #[cfg(windows)]
            _job: job,
        };
        #[cfg(windows)]
        assigned?;
        let input = program.child.stdin.as_mut().ok_or("No input")?;
        writeln!(input, "{first}")?;
        Ok(program)
    }

    /// The order as the session program needs it, with a key made for this attempt alone.
    fn first_line(&self, saved: &Saved, discard: bool) -> Result<Value, HostError> {
        let session_key = SigningKey::generate(&mut rand::rng());
        let end = now_ms() + 12 * 60 * 60 * 1000;
        let (_, delegation) = identity::delegate(&self.key, &session_key, &saved.order.link, end)
            .map_err(|_| "No delegation")?;
        Ok(json!({
            "link": saved.order.link, "sends": saved.order.sends, "otherKey": saved.order.other_key,
            "sessionKey": identity::secret_text(&session_key), "delegationEnd": end, "delegation": delegation,
            "path": saved.order.path, "mark": saved.mark, "finished": saved.finished, "discard": discard,
            "homeOnly": crate::home_only(),
        }))
    }

    /// Takes away what arrived of a copy that will not go on.
    fn discard(&self, entry: &Entry) {
        let saved = entry.saved();
        if saved.order.sends {
            return;
        }
        if let Ok(mut program) = self
            .first_line(&saved, true)
            .and_then(|line| self.program(&line))
        {
            // Its input stays open until it has read the order; it ends by itself.
            for _ in 0..50 {
                if !matches!(program.child.try_wait(), Ok(None)) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    fn run(
        &self,
        entry: &Arc<Entry>,
        order: &Order,
        talk: &mut Talk,
        met: Met,
    ) -> Result<Went, HostError> {
        let mut program = self.program(&self.first_line(&entry.saved(), false)?)?;
        let output = program.child.stdout.take().ok_or("No output")?;
        let (tell, told) = mpsc::channel::<Said>();
        thread::spawn(move || {
            let mut reader = BufReader::new(output);
            loop {
                let mut line = String::new();
                match Read::take(&mut reader, LINE).read_line(&mut line) {
                    Ok(count) if count > 0 && line.ends_with('\n') => {}
                    _ => break,
                }
                let Ok(said) = serde_json::from_str(&line) else {
                    break;
                };
                if tell.send(said).is_err() {
                    break;
                }
            }
        });
        talk.of = met.visit;
        let servers = relay_servers(met.ice_servers, crate::home_only());
        let mut hear = Some(json!({"messages": met.messages, "iceServers": servers}));
        talk.heard = met.messages.len();
        let mut next_visit = Instant::now();
        let mut stopping = false;
        loop {
            if let Some(line) = hear.take() {
                let input = program.child.stdin.as_mut().ok_or("No input")?;
                writeln!(input, "{line}")?;
            }
            let off = self.cancel.load(Ordering::Acquire) || !crate::local_access().copies;
            if !stopping && (off || entry.stop.load(Ordering::Acquire)) {
                if self.cancel.load(Ordering::Acquire) {
                    return Ok(Went::Again);
                }
                stopping = true;
                hear = Some(json!({"stop": true}));
                continue;
            }
            match told.recv_timeout(Duration::from_millis(100)) {
                Ok(Said::Say { text }) => {
                    talk.said.push(text);
                    // What it says next usually belongs with it.
                    while let Ok(more) = told.recv_timeout(Duration::from_millis(20)) {
                        match more {
                            Said::Say { text } => talk.said.push(text),
                            other => {
                                if let Some(went) = self.note(entry, other) {
                                    return Ok(went);
                                }
                            }
                        }
                    }
                    next_visit = Instant::now();
                }
                Ok(other) => {
                    if let Some(went) = self.note(entry, other) {
                        return Ok(went);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Went::Again),
            }
            if stopping || Instant::now() < next_visit {
                continue;
            }
            let copying = entry.copying.load(Ordering::Acquire);
            match self.visit(order, talk, if copying { 0 } else { 300 }) {
                Visit::Met(met) => {
                    // The other side began again: whatever this program knows of it is worth nothing.
                    // Nobody there tells nothing while a copy is going: the server may have started again.
                    if met.visit != talk.of
                        && (met.visit.is_some() || !copying)
                        && !talk.adopts(&met)
                    {
                        return Ok(if met.visit.is_some() {
                            Went::Anew
                        } else {
                            Went::Again
                        });
                    }
                    if met.visit == talk.of && !met.messages.is_empty() {
                        talk.heard += met.messages.len();
                        hear = Some(json!({"messages": met.messages}));
                    }
                }
                Visit::Gone => return Ok(Went::Ended("removed".into())),
                // A server that is away does not disturb a copy that is going.
                Visit::Failed if copying => {}
                Visit::Failed => return Ok(Went::Again),
            }
            next_visit = Instant::now()
                + if copying {
                    Duration::from_secs(10)
                } else {
                    Duration::from_millis(200)
                };
        }
    }

    /// Remembers what the program reported; the end of the attempt, if this was it.
    fn note(&self, entry: &Entry, said: Said) -> Option<Went> {
        match said {
            Said::Say { .. } => None,
            Said::Mark { mark } => {
                lock(&entry.saved).mark = Some(mark);
                self.keep();
                None
            }
            Said::Progress { sent, size } => {
                entry.sent.store(sent, Ordering::Relaxed);
                entry.size.store(size, Ordering::Relaxed);
                entry.copying.store(true, Ordering::Release);
                None
            }
            Said::Named { name, size } => {
                entry.size.store(size, Ordering::Relaxed);
                entry.copying.store(true, Ordering::Release);
                let new = lock(&entry.saved).named.replace(name.clone()) != Some(name);
                if new {
                    self.keep();
                }
                None
            }
            Said::Way { relayed } => {
                entry.relayed.store(relayed, Ordering::Relaxed);
                None
            }
            Said::Kept { name } => {
                self.arrived(entry, name);
                None
            }
            Said::Done { name } => Some(Went::Done(name)),
            Said::Ended { reason } => Some(Went::Ended(reason)),
            Said::Again => Some(Went::Again),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_on_a_computer_kept_to_its_own_network_gets_no_relay() {
        let offered = || {
            vec![
                json!({"urls": ["turn:relay.example.test:3478"], "username": "u", "credential": "c"}),
            ]
        };
        assert!(relay_servers(offered(), true).is_empty());
        assert_eq!(relay_servers(offered(), false), offered());
    }

    #[test]
    fn two_that_were_cut_off_find_each_other_again() {
        let met = |visit: Option<&str>, messages: usize| Met {
            visit: visit.map(Into::into),
            messages: vec!["m".into(); messages],
            ice_servers: Vec::new(),
        };
        // The first time, whoever is there is new.
        let mut talk = Talk::new(None);
        assert!(!talk.meets(&met(None, 0)));
        assert!(talk.meets(&met(Some("a"), 2)));
        // After an attempt with "a", what "a" left behind is not worth another one; its next visit is.
        let mut talk = Talk::new(Some(("a".into(), 1)));
        assert!(!talk.meets(&met(Some("a"), 2)));
        assert_eq!(talk.heard, 3);
        assert!(talk.meets(&met(Some("b"), 0)));
        assert!(!talk.meets(&met(None, 0)));
        assert_eq!((talk.of.as_deref(), talk.heard), (None, 0));
        // It begins again before it said a word: what this side said still reaches it. After that, both begin anew.
        talk.of = Some("b".into());
        talk.heard = 0;
        assert!(talk.adopts(&met(Some("c"), 1)));
        assert_eq!(talk.of.as_deref(), Some("c"));
        talk.heard = 1;
        assert!(!talk.adopts(&met(Some("d"), 1)));
        assert!(!talk.adopts(&met(None, 0)));
    }

    #[test]
    fn an_order_names_another_computer_its_key_and_something_that_is_there() {
        let folder = std::env::temp_dir();
        let file = folder.join(format!("beacon-copy-{}", uuid::Uuid::new_v4()));
        fs::write(&file, b"x").unwrap();
        let me = uuid::Uuid::new_v4().to_string();
        let good = Order {
            link: uuid::Uuid::new_v4().to_string(),
            sends: true,
            other: uuid::Uuid::new_v4().to_string(),
            other_key: identity::public_key_text(&SigningKey::from_bytes(&[5; 32])),
            path: file.clone(),
        };
        let with = |change: &dyn Fn(&mut Order)| {
            let mut order = good.clone();
            change(&mut order);
            check(&order, &me)
        };
        assert_eq!(with(&|_| {}), Ok(()));
        assert_eq!(
            with(&|order| {
                order.sends = false;
                order.path = folder.clone();
            }),
            Ok(())
        );
        assert_eq!(with(&|order| order.other = me.clone()), Err("order"));
        assert_eq!(with(&|order| order.link = "../x".into()), Err("order"));
        assert_eq!(
            with(&|order| order.other_key = "short".into()),
            Err("order")
        );
        assert_eq!(with(&|order| order.path = "x.txt".into()), Err("order"));
        // A whole folder may be sent, too.
        assert_eq!(with(&|order| order.path = folder.clone()), Ok(()));
        assert_eq!(with(&|order| order.sends = false), Err("source"));
        assert_eq!(
            with(&|order| order.path = folder.join("not-there-at-all")),
            Err("source")
        );
        let _ = fs::remove_file(file);
    }
}
