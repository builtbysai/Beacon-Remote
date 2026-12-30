//! What is wrong with this computer (ADR 0118): drives, services, crashes, load, the network next to it, the printer and
//! pending restarts. It only reads what Windows tells any program of the signed-in person, changes nothing itself (see `check_fix`) and gives back
//! findings, not logs: the page puts them into words. A name of a program, service or printer is in one only where the
//! finding is about it.
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};

/// One area gets this long; what did not answer by then is said to be unchecked.
const PATIENCE: Duration = Duration::from_secs(12);
const GB: u64 = 1 << 30;
/// Less than this is not worth a button.
const WORTH: u64 = 100 << 20;

type Found = Result<Vec<Value>, std::io::Error>;
type Area = (&'static str, fn() -> Found);
const AREAS: [Area; 7] = [
    ("drives", drives),
    ("services", services),
    ("crashes", crashes),
    ("load", load),
    ("network", network),
    ("printer", printer),
    ("restart", restart),
];

/// Looks everywhere at once. Areas that failed or took too long are named in `unread`.
pub async fn look() -> Value {
    let looks = AREAS.map(|(area, look)| (area, tokio::task::spawn_blocking(look)));
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let (mut findings, mut unread) = (Vec::new(), Vec::new());
    for (area, look) in looks {
        match tokio::time::timeout_at(deadline, look).await {
            Ok(Ok(Ok(found))) => findings.extend(found),
            _ => unread.push(area),
        }
    }
    json!({"type": "findings", "findings": findings, "unread": unread})
}

fn last_error() -> std::io::Error {
    std::io::Error::last_os_error()
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
/// A NUL-terminated string Windows owns; empty for none.
unsafe fn text(from: *const u16) -> String {
    if from.is_null() {
        return String::new();
    }
    let mut length = 0;
    while *from.add(length) != 0 {
        length += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(from, length))
}
/// A name as it may be shown: short, and without control characters.
fn name(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect::<String>()
        .trim()
        .to_owned()
}

// ---- Drives -------------------------------------------------------------------------------------------------------

/// As in ADR 0101: less than a tenth and less than 20 GB, and never a small partition.
fn almost_full(free: u64, total: u64) -> bool {
    total >= 4 * GB && free < 20 * GB && free < total / 10
}

/// What a folder takes, as far as it can be counted in the time given. Links are not followed.
fn folder_size(folder: &Path, until: Instant) -> u64 {
    let (mut size, mut open) = (0, vec![folder.to_owned()]);
    while let Some(folder) = open.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if Instant::now() > until {
                return size;
            }
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if about.is_dir() {
                open.push(entry.path());
            } else if about.is_file() {
                size += about.len();
            }
        }
    }
    size
}

pub fn recycled(root: &[u16]) -> u64 {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut about: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    about.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    if unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut about) } < 0 {
        return 0;
    }
    let size = about.i64Size;
    u64::try_from(size).unwrap_or(0)
}

fn drives() -> Found {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    const FIXED: u32 = 3;
    let present = unsafe { GetLogicalDrives() };
    if present == 0 {
        return Err(last_error());
    }
    let mut found = Vec::new();
    for letter in (0..26u8)
        .filter(|at| present & (1 << at) != 0)
        .map(|at| char::from(b'A' + at))
    {
        let root = wide(&format!("{letter}:\\"));
        let (mut free, mut total) = (0, 0);
        if unsafe { GetDriveTypeW(root.as_ptr()) } != FIXED
            || unsafe {
                GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free)
            } == 0
            || !almost_full(free, total)
        {
            continue;
        }
        // Three places a person can empty without asking anybody. Nothing else is looked through.
        let until = Instant::now() + Duration::from_secs(4);
        let on_it = |folder: Option<PathBuf>| {
            folder
                .filter(|folder| folder.starts_with(format!("{letter}:\\")))
                .map_or(0, |folder| folder_size(&folder, until))
        };
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let (recycled, temporary) = (recycled(&root), on_it(Some(std::env::temp_dir())));
        let mut fixes = Vec::new();
        // Only where it makes a difference.
        if recycled >= WORTH {
            fixes.push("recycle");
        }
        if temporary >= WORTH && crate::check_fix::clearable(until) >= WORTH {
            fixes.push("temporary");
        }
        found.push(json!({
            "code": "drive", "name": format!("{letter}:"), "free": free, "total": total,
            "recycled": recycled,
            "downloads": on_it(home.map(|home| home.join("Downloads"))),
            "temporary": temporary, "fixes": fixes,
        }));
    }
    Ok(found)
}

// ---- Services -----------------------------------------------------------------------------------------------------

/// Services whose standstill a person notices, by what stops working. Any other one counts only if it failed: many
/// that start with Windows end by themselves when they are done.
const NEEDED: [(&str, &str); 8] = [
    ("Spooler", "printing"),
    ("Audiosrv", "sound"),
    ("AudioEndpointBuilder", "sound"),
    ("Dhcp", "network"),
    ("Dnscache", "network"),
    ("NlaSvc", "network"),
    ("WlanSvc", "wifi"),
    ("LanmanWorkstation", "shares"),
];
const NEVER_STARTED: u32 = 1077;

/// What a stopped service that should start with Windows means: what it is for, or "" for any other; None for nothing.
fn stopped(service: &str, exit: u32) -> Option<&'static str> {
    NEEDED
        .iter()
        .find(|(needed, _)| needed.eq_ignore_ascii_case(service))
        .map(|(_, use_)| *use_)
        .or_else(|| (exit != 0 && exit != NEVER_STARTED).then_some(""))
}

fn services() -> Found {
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
        QueryServiceConfigW, ENUM_SERVICE_STATUS_PROCESSW, QUERY_SERVICE_CONFIGW,
        SC_ENUM_PROCESS_INFO, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_AUTO_START, SERVICE_INACTIVE,
        SERVICE_QUERY_CONFIG, SERVICE_STOPPED, SERVICE_WIN32,
    };
    struct Service(windows_sys::Win32::System::Services::SC_HANDLE);
    impl Drop for Service {
        fn drop(&mut self) {
            unsafe { CloseServiceHandle(self.0) };
        }
    }
    let manager = unsafe {
        OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_ENUMERATE_SERVICE,
        )
    };
    if manager.is_null() {
        return Err(last_error());
    }
    let manager = Service(manager);
    // The most one call gives; `resume` carries on where it stopped.
    let mut buffer = vec![0u64; 256 * 1024 / 8];
    let mut resume = 0;
    let mut found = Vec::new();
    loop {
        let (mut needed, mut count) = (0, 0);
        let ok = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_INACTIVE,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                std::ptr::null(),
            )
        };
        if ok == 0 && resume == 0 {
            return Err(last_error());
        }
        let entries = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        for entry in entries {
            let status = &entry.ServiceStatusProcess;
            let service = unsafe { text(entry.lpServiceName) };
            let Some(used_for) = stopped(&service, status.dwWin32ExitCode)
                .filter(|_| status.dwCurrentState == SERVICE_STOPPED)
            else {
                continue;
            };
            let open =
                unsafe { OpenServiceW(manager.0, entry.lpServiceName, SERVICE_QUERY_CONFIG) };
            if open.is_null() {
                continue;
            }
            let open = Service(open);
            let mut config = vec![0u64; 8 * 1024 / 8];
            let mut size = 0;
            let auto = unsafe {
                QueryServiceConfigW(open.0, config.as_mut_ptr().cast(), 8 * 1024, &mut size) != 0
                    && (*config.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()).dwStartType
                        == SERVICE_AUTO_START
            };
            if auto {
                found.push(json!({"code": "service", "for": used_for,
                    "name": name(&unsafe { text(entry.lpDisplayName) })}));
            }
        }
        if ok != 0 {
            return Ok(found);
        }
    }
}

// ---- Crashes ------------------------------------------------------------------------------------------------------

/// Often enough to be worth a word, in seven days.
const CRASHES: usize = 3;

/// The first value an event carries, for "Application Error" and "Application Hang" the program's file name.
fn first_value(event: &str) -> Option<String> {
    let data = &event[event.find("<Data")?..];
    let data = &data[data.find('>')? + 1..];
    let value = data[..data.find("</Data>")?]
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    Some(name(&value)).filter(|value| !value.is_empty())
}

/// When an event was, as Windows writes it (UTC).
fn moment(event: &str) -> Option<String> {
    let at = &event[event.find("SystemTime=")? + "SystemTime=".len() + 1..];
    let at = &at[..at.find(['\'', '"'])?];
    (at.len() <= 40).then(|| at.to_owned())
}

/// The newest events of the last seven days that fit, as XML; at most 500.
fn events(log: &str, which: &str) -> Result<Vec<String>, std::io::Error> {
    use windows_sys::Win32::System::EventLog::{
        EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
        EvtRenderEventXml, EVT_HANDLE,
    };
    struct Event(EVT_HANDLE);
    impl Drop for Event {
        fn drop(&mut self) {
            unsafe { EvtClose(self.0) };
        }
    }
    const WEEK_MS: u32 = 7 * 24 * 60 * 60 * 1000;
    let query = wide(&format!(
        "*[System[({which}) and TimeCreated[timediff(@SystemTime)<={WEEK_MS}]]]"
    ));
    let results = unsafe {
        EvtQuery(
            0,
            wide(log).as_ptr(),
            query.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    };
    if results == 0 {
        return Err(last_error());
    }
    let results = Event(results);
    let mut found = Vec::new();
    while found.len() < 500 {
        let (mut next, mut count) = ([0; 16], 0);
        if unsafe { EvtNext(results.0, 16, next.as_mut_ptr(), 1000, 0, &mut count) } == 0 {
            break;
        }
        for event in &next[..count as usize] {
            let event = Event(*event);
            let mut buffer = vec![0u16; 32 * 1024];
            let (mut used, mut properties) = (0, 0);
            if unsafe {
                EvtRender(
                    0,
                    event.0,
                    EvtRenderEventXml,
                    (buffer.len() * 2) as u32,
                    buffer.as_mut_ptr().cast(),
                    &mut used,
                    &mut properties,
                )
            } != 0
            {
                buffer.truncate((used as usize / 2).saturating_sub(1));
                found.push(String::from_utf16_lossy(&buffer));
            }
        }
    }
    Ok(found)
}

/// The programs that stopped working often: name, how often, and when last. The newest event comes first.
fn often(events: &[String]) -> Vec<(String, usize, Option<String>)> {
    let mut counts: HashMap<String, (String, usize, Option<String>)> = HashMap::new();
    for event in events {
        let Some(name) = first_value(event) else {
            continue;
        };
        counts
            .entry(name.to_lowercase())
            .or_insert_with(|| (name, 0, moment(event)))
            .1 += 1;
    }
    let mut often: Vec<_> = counts
        .into_values()
        .filter(|(_, times, _)| *times >= CRASHES)
        .collect();
    often.sort_by(|one, other| other.1.cmp(&one.1).then_with(|| one.0.cmp(&other.0)));
    often.truncate(3);
    often
}

fn crashes() -> Found {
    let programs = events(
        "Application",
        "Provider[@Name='Application Error'] and EventID=1000 or Provider[@Name='Application Hang'] and EventID=1002",
    )?;
    let mut found: Vec<Value> = often(&programs)
        .into_iter()
        .map(|(name, times, last)| json!({"code": "crash", "name": name, "times": times, "last": last}))
        .collect();
    // Windows notes at the next start that it was not shut down: a blue screen, a held power button or no power.
    let stops = events(
        "System",
        "Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41",
    )?;
    if !stops.is_empty() {
        found.push(json!({"code": "stopped", "times": stops.len()}));
    }
    // Bad blocks, a drive that says it will fail, a damaged file system.
    let disk = events(
        "System",
        "Provider[@Name='disk'] and (EventID=7 or EventID=52) or Provider[@Name='Ntfs' or @Name='Microsoft-Windows-Ntfs'] and EventID=55",
    )?;
    if !disk.is_empty() {
        found.push(json!({"code": "disk", "times": disk.len()}));
    }
    Ok(found)
}

// ---- Processor and memory -------------------------------------------------------------------------------------------

pub struct Program {
    pub name: String,
    time: u64,
    memory: u64,
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// The running programs this person may ask about, by process.
pub fn programs() -> Result<HashMap<u32, Program>, std::io::Error> {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if list == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut programs = HashMap::new();
    let mut more = unsafe { Process32FirstW(list, &mut entry) } != 0;
    while more {
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID) };
        if !process.is_null() {
            let none = FILETIME::default();
            let (mut made, mut ended, mut kernel, mut user) = (none, none, none, none);
            let mut memory = PROCESS_MEMORY_COUNTERS::default();
            let timed =
                unsafe { GetProcessTimes(process, &mut made, &mut ended, &mut kernel, &mut user) }
                    != 0;
            unsafe {
                K32GetProcessMemoryInfo(
                    process,
                    &mut memory,
                    size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                );
                CloseHandle(process);
            }
            if timed {
                programs.insert(
                    entry.th32ProcessID,
                    Program {
                        name: name(&unsafe { text(entry.szExeFile.as_ptr()) }),
                        time: ticks(kernel) + ticks(user),
                        memory: memory.WorkingSetSize as u64,
                    },
                );
            }
        }
        more = unsafe { Process32NextW(list, &mut entry) } != 0;
    }
    unsafe { CloseHandle(list) };
    Ok(programs)
}

/// The program that takes most, all its processes together, if it takes at least a third of what is in use: then
/// closing it helps.
fn most(shares: impl Iterator<Item = (String, u64)>, in_use: u64) -> Option<String> {
    let mut sums: HashMap<String, u64> = HashMap::new();
    for (name, share) in shares {
        *sums.entry(name).or_default() += share;
    }
    sums.into_iter()
        .max_by_key(|(_, sum)| *sum)
        .filter(|(_, sum)| *sum * 3 >= in_use)
        .map(|(name, _)| name)
}

fn closing(name: Option<&str>, running: &HashMap<u32, Program>) -> Vec<&'static str> {
    name.filter(|name| crate::check_fix::closable(name, running))
        .map_or(Vec::new(), |_| vec!["close"])
}

fn load() -> Found {
    use windows_sys::Win32::System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    };
    /// Idle and total so far. Windows counts idle time as part of the kernel's.
    fn system() -> Result<(u64, u64), std::io::Error> {
        let none = FILETIME::default();
        let (mut idle, mut kernel, mut user) = (none, none, none);
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return Err(last_error());
        }
        Ok((ticks(idle), ticks(kernel) + ticks(user)))
    }
    let (before, (idle, all)) = (programs()?, system()?);
    // Long enough that opening one window is not a busy computer. The check's own work is small beside it.
    std::thread::sleep(Duration::from_secs(4));
    let (after, (idle_now, all_now)) = (programs()?, system()?);
    let all = (all_now - all).max(1);
    let busy = all.saturating_sub(idle_now - idle);
    let mut found = Vec::new();
    if busy * 100 >= all * 85 {
        let shares = after.iter().filter_map(|(id, now)| {
            let then = before.get(id).filter(|then| then.name == now.name)?;
            Some((now.name.clone(), now.time.saturating_sub(then.time)))
        });
        let name = most(shares, busy);
        found.push(
            json!({"code": "processor", "percent": busy * 100 / all, "fixes": closing(name.as_deref(), &after), "name": name}),
        );
    }
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) } == 0 {
        return Err(last_error());
    }
    if memory.dwMemoryLoad >= 90 {
        let shares = after.values().map(|now| (now.name.clone(), now.memory));
        let in_use = memory.ullTotalPhys - memory.ullAvailPhys;
        let name = most(shares, in_use);
        found.push(
            json!({"code": "memory", "percent": memory.dwMemoryLoad, "fixes": closing(name.as_deref(), &after), "name": name}),
        );
    }
    Ok(found)
}

// ---- Network ------------------------------------------------------------------------------------------------------

/// "Who serves the root?": every name server can answer it, and it names nobody.
const QUESTION: [u8; 17] = [0xbe, 0xac, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 1];

/// Whether a name server answers at all, asked three times.
fn answers(server: std::net::SocketAddr) -> bool {
    let here: std::net::SocketAddr = if server.is_ipv4() {
        (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let Ok(socket) = std::net::UdpSocket::bind(here) else {
        return true;
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(1500)));
    if socket.connect(server).is_err() {
        return false;
    }
    (0..3).any(|_| {
        let mut answer = [0u8; 1500];
        socket.send(&QUESTION).is_ok()
            && socket
                .recv(&mut answer)
                .is_ok_and(|length| length >= 12 && answer[..2] == QUESTION[..2])
    })
}

/// Round trips to the router in milliseconds; None for each that was lost.
fn trips(router: std::net::Ipv4Addr) -> Vec<Option<u32>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
    };
    let icmp = unsafe { IcmpCreateFile() };
    let trips = (0..12)
        .map(|_| {
            let sent = [0u8; 32];
            let mut reply = [0u64; 32];
            let count = unsafe {
                IcmpSendEcho(
                    icmp,
                    u32::from_ne_bytes(router.octets()),
                    sent.as_ptr().cast(),
                    sent.len() as u16,
                    std::ptr::null(),
                    reply.as_mut_ptr().cast(),
                    size_of_val(&reply) as u32,
                    500,
                )
            };
            let reply = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
            (count > 0 && reply.Status == 0).then_some(reply.RoundTripTime)
        })
        .collect();
    unsafe { IcmpCloseHandle(icmp) };
    trips
}

/// A bad way to the router: lost packets in a hundred and the middle round trip. A router that never answers is a
/// setting, not a fault.
fn weak(trips: &[Option<u32>]) -> Option<(usize, u32)> {
    let mut came: Vec<u32> = trips.iter().flatten().copied().collect();
    came.sort_unstable();
    let middle = *came.get(came.len() / 2)?;
    let lost = (trips.len() - came.len()) * 100 / trips.len();
    (lost >= 15 || middle >= 50).then_some((lost, middle))
}

fn network() -> Found {
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
    use windows_sys::Win32::{
        NetworkManagement::{
            IpHelper::{
                GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, IF_TYPE_IEEE80211,
                IP_ADAPTER_ADDRESSES_LH,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{
            AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
        },
    };
    /// Name servers Windows lists where nobody has set one; nothing is there.
    fn placeholder(address: &Ipv6Addr) -> bool {
        address.segments()[..4] == [0xfec0, 0, 0, 0xffff]
    }
    unsafe fn address(of: &SOCKET_ADDRESS, port: u16) -> Option<SocketAddr> {
        if of.lpSockaddr.is_null() {
            return None;
        }
        match (*of.lpSockaddr).sa_family {
            AF_INET => {
                let v4 = &*of.lpSockaddr.cast::<SOCKADDR_IN>();
                Some((Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes()), port).into())
            }
            AF_INET6 => {
                let v6 = &*of.lpSockaddr.cast::<SOCKADDR_IN6>();
                let ip = Ipv6Addr::from(v6.sin6_addr.u.Byte);
                Some(SocketAddrV6::new(ip, port, 0, v6.Anonymous.sin6_scope_id).into())
            }
            _ => None,
        }
    }
    let mut size = 64 * 1024;
    let mut buffer = vec![0u64; size as usize / 8];
    let code = unsafe {
        GetAdaptersAddresses(
            AF_UNSPEC as u32,
            GAA_FLAG_INCLUDE_GATEWAYS,
            std::ptr::null(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 {
        return Err(std::io::Error::from_raw_os_error(code as i32));
    }
    let mut routers: Vec<(Ipv4Addr, bool)> = Vec::new();
    let mut servers: Vec<SocketAddr> = Vec::new();
    let mut at = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // The list lives in `buffer`, which outlives this loop.
    while let Some(adapter) = unsafe { at.as_ref() } {
        at = adapter.Next;
        // Only what leads somewhere: virtual networks of this computer have no router.
        if adapter.OperStatus != IfOperStatusUp || adapter.FirstGatewayAddress.is_null() {
            continue;
        }
        let mut router = adapter.FirstGatewayAddress;
        while let Some(one) = unsafe { router.as_ref() } {
            router = one.Next;
            if let Some(SocketAddr::V4(v4)) = unsafe { address(&one.Address, 0) } {
                routers.push((*v4.ip(), adapter.IfType == IF_TYPE_IEEE80211));
            }
        }
        let mut server = adapter.FirstDnsServerAddress;
        while let Some(one) = unsafe { server.as_ref() } {
            server = one.Next;
            let Some(found) = (unsafe { address(&one.Address, 53) }) else {
                continue;
            };
            let empty = matches!(found, SocketAddr::V6(v6) if placeholder(v6.ip()));
            if !empty && !servers.contains(&found) {
                servers.push(found);
            }
        }
    }
    servers.truncate(6);
    routers.truncate(2);
    let asked: Vec<_> = servers
        .into_iter()
        .map(|server| (server, std::thread::spawn(move || answers(server))))
        .collect();
    let mut found = Vec::new();
    for (router, wifi) in routers {
        if let Some((lost, delay)) = weak(&trips(router)) {
            found.push(json!({"code": "router", "lost": lost, "delay": delay, "wifi": wifi}));
        }
    }
    for (server, asked) in asked {
        if !asked.join().unwrap_or(true) {
            found.push(json!({"code": "names", "name": server.ip().to_string()}));
        }
    }
    Ok(found)
}

// ---- Printer ------------------------------------------------------------------------------------------------------

/// What keeps a printer from printing, from what Windows says about it.
fn printer_trouble(status: u32, attributes: u32) -> Option<&'static str> {
    use windows_sys::Win32::Graphics::Printing::{
        PRINTER_ATTRIBUTE_WORK_OFFLINE, PRINTER_STATUS_ERROR, PRINTER_STATUS_NOT_AVAILABLE,
        PRINTER_STATUS_NO_TONER, PRINTER_STATUS_OFFLINE, PRINTER_STATUS_PAPER_JAM,
        PRINTER_STATUS_PAPER_OUT, PRINTER_STATUS_PAUSED,
    };
    let is = |bits: u32| status & bits != 0;
    if is(PRINTER_STATUS_PAUSED) {
        Some("paused")
    } else if is(PRINTER_STATUS_PAPER_JAM) {
        Some("jam")
    } else if is(PRINTER_STATUS_PAPER_OUT) {
        Some("paper")
    } else if is(PRINTER_STATUS_NO_TONER) {
        Some("ink")
    } else if is(PRINTER_STATUS_OFFLINE | PRINTER_STATUS_NOT_AVAILABLE)
        || attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0
    {
        Some("offline")
    } else if is(PRINTER_STATUS_ERROR) {
        Some("error")
    } else {
        None
    }
}

/// The person's default printer only.
fn printer() -> Found {
    use windows_sys::Win32::Graphics::Printing::{
        ClosePrinter, GetDefaultPrinterW, GetPrinterW, OpenPrinterW, PRINTER_INFO_2W,
    };
    let mut chosen = [0u16; 512];
    let mut length = chosen.len() as u32;
    // None chosen, or the print service stands still, which the services say.
    if unsafe { GetDefaultPrinterW(chosen.as_mut_ptr(), &mut length) } == 0 {
        return Ok(Vec::new());
    }
    let mut printer = Default::default();
    if unsafe { OpenPrinterW(chosen.as_ptr(), &mut printer, std::ptr::null()) } == 0 {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0u64; 64 * 1024 / 8];
    let mut needed = 0;
    let ok = unsafe {
        GetPrinterW(
            printer,
            2,
            buffer.as_mut_ptr().cast(),
            64 * 1024,
            &mut needed,
        )
    };
    let error = last_error();
    unsafe { ClosePrinter(printer) };
    if ok == 0 {
        return Err(error);
    }
    let about = unsafe { &*buffer.as_ptr().cast::<PRINTER_INFO_2W>() };
    Ok(printer_trouble(about.Status, about.Attributes)
        .map(|why| {
            json!({"code": "printer", "why": why, "jobs": about.cJobs,
                "name": name(&unsafe { text(chosen.as_ptr()) })})
        })
        .into_iter()
        .collect())
}

// ---- Restart ------------------------------------------------------------------------------------------------------

fn restart() -> Found {
    use windows_sys::Win32::System::{
        Registry::{RegCloseKey, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_READ},
        SystemInformation::GetTickCount64,
    };
    // Windows makes this key when an update waits for a restart and removes it with the restart.
    let key =
        wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired");
    let mut open = Default::default();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, KEY_READ, &mut open) } == 0 {
        unsafe { RegCloseKey(open) };
        return Ok(vec![json!({"code": "updates"})]);
    }
    let days = unsafe { GetTickCount64() } / (24 * 60 * 60 * 1000);
    Ok(if days >= 30 {
        vec![json!({"code": "uptime", "days": days})]
    } else {
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn every_area_of_this_computer_can_be_read() {
        let said = look().await;
        assert_eq!(said["unread"], json!([]), "{said}");
        for finding in said["findings"].as_array().unwrap() {
            assert!(finding["code"].is_string(), "{finding}");
        }
    }

    #[test]
    fn a_service_counts_when_it_is_needed_or_has_failed() {
        assert_eq!(stopped("spooler", 0), Some("printing"));
        assert_eq!(stopped("SomeUpdater", 0), None);
        assert_eq!(stopped("SomeUpdater", NEVER_STARTED), None);
        assert_eq!(stopped("SomeUpdater", 1067), Some(""));
    }

    #[test]
    fn a_program_counts_from_its_third_crash() {
        let event = |name: &str| {
            format!("<Event><System><TimeCreated SystemTime='{name}-time'/></System><EventData><Data Name='AppName'>{name}</Data><Data>1.0</Data></EventData></Event>")
        };
        assert_eq!(first_value(&event("a &amp; b.exe")).unwrap(), "a & b.exe");
        assert_eq!(first_value("<Event/>"), None);
        assert_eq!(first_value(&event("")), None);
        let names = ["Bad.exe", "bad.exe", "once.exe", "BAD.EXE"].map(event);
        assert_eq!(
            often(&names),
            [("Bad.exe".to_owned(), 3, Some("Bad.exe-time".to_owned()))]
        );
    }

    #[test]
    fn a_router_that_never_answers_is_not_a_fault() {
        assert_eq!(weak(&[None; 12]), None);
        assert_eq!(weak(&[Some(2); 12]), None);
        assert_eq!(weak(&[Some(80); 12]), Some((0, 80)));
        let mut lossy = [Some(3); 12];
        lossy[..3].fill(None);
        assert_eq!(weak(&lossy), Some((25, 3)));
    }

    #[test]
    fn a_name_server_that_is_not_there_is_noticed() {
        // This computer's own address without one, so nothing leaves it.
        assert!(!answers(([127, 0, 0, 1], 9).into()));
    }

    #[test]
    fn the_heaviest_program_is_named_only_if_it_matters() {
        let shares = |a: u64| [("a".to_owned(), a), ("b".into(), 10), ("a".into(), a)];
        assert_eq!(most(shares(30).into_iter(), 100).as_deref(), Some("a"));
        assert_eq!(most(shares(10).into_iter(), 100), None);
        assert!(almost_full(5 * GB, 100 * GB) && !almost_full(30 * GB, 1000 * GB));
        assert!(!almost_full(GB / 10, GB), "a recovery partition");
        assert_eq!(printer_trouble(0, 0), None);
        assert_eq!(printer_trouble(0, 0x400), Some("offline"));
    }
}
