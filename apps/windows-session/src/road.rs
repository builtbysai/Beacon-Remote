//! Which way a direct connection takes when several lead to the other device: cable, then Wi-Fi, then a private network
//! (VPN). ICE takes the best pair that has answered, and gives every address of a computer the same rank. The browser's
//! ranks then decided, which put a VPN's detour of 46 ms before a cable of 1 ms.
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

/// How long a VPN's address waits. The first pair that answers is final, so the network's own addresses, whose names may
/// take a moment to look up, get to answer first. With no other way the connection starts this much later.
const HEAD_START: Duration = Duration::from_millis(300);

/// How many addresses of a viewer may wait for its answer. They come first, and a computer with many adapters has many.
pub const MAX_WAITING: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Road {
    /// A private network, or the address of one.
    Tunnel,
    Unknown,
    Wifi,
    Cable,
}

impl Road {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tunnel => "VPN",
            Self::Unknown => "unknown",
            Self::Wifi => "Wi-Fi",
            Self::Cable => "cable",
        }
    }
    /// The local preference of RFC 8445, 5.1.2.1.
    fn preference(self) -> u32 {
        match self {
            Self::Tunnel => 0x3fff,
            Self::Unknown => 0x7fff,
            Self::Wifi => 0xbfff,
            Self::Cable => 0xffff,
        }
    }
}

/// `candidate` ranked by the way that leads to it, and that way. Only an address of the other device itself is ranked; what a
/// router or relay stands for keeps its place behind those.
pub fn ranked(candidate: &str) -> (String, Option<Road>) {
    ranked_by(candidate, road)
}

fn ranked_by(candidate: &str, road: impl Fn(IpAddr) -> Road) -> (String, Option<Road>) {
    let mut words: Vec<&str> = candidate.split(' ').collect();
    let address = match words[..] {
        [_, _, transport, _, address, _, "typ", "host", ..]
            if transport.eq_ignore_ascii_case("udp") =>
        {
            address.parse().ok()
        }
        _ => None,
    };
    let Some(address) = address else {
        return (candidate.to_owned(), None);
    };
    let road = road(address);
    let priority = ((126 << 24) | (road.preference() << 8) | 255).to_string();
    words[3] = &priority;
    (words.join(" "), Some(road))
}

/// Whether `candidate` leads through a VPN.
pub fn tunnel(candidate: &str) -> bool {
    ranked(candidate).1 == Some(Road::Tunnel)
}

/// Returns when `candidate` may be tried.
pub async fn turn(candidate: &str) {
    if tunnel(candidate) {
        tokio::time::sleep(HEAD_START).await;
    }
}

fn road(address: IpAddr) -> Road {
    // 100.64.0.0/10: Tailscale and its like. A provider's own addresses in it never come from the other device itself.
    if matches!(address, IpAddr::V4(v4) if v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
    {
        return Road::Tunnel;
    }
    adapter(SocketAddr::new(address, 9)).unwrap_or(Road::Unknown)
}

/// The kind of adapter Windows would send to `address` with.
#[cfg(windows)]
fn adapter(address: SocketAddr) -> Option<Road> {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{
            GetBestInterfaceEx, GetIfEntry2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
            IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, MIB_IF_ROW2,
        },
        Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6},
    };
    let mut index = 0u32;
    // SAFETY: each address is a whole, zeroed structure of its family and lives through the call.
    let found = unsafe {
        match address {
            SocketAddr::V4(v4) => {
                let mut to: SOCKADDR_IN = std::mem::zeroed();
                to.sin_family = AF_INET;
                to.sin_addr.S_un.S_addr = u32::from_ne_bytes(v4.ip().octets());
                GetBestInterfaceEx((&raw const to).cast(), &mut index)
            }
            SocketAddr::V6(v6) => {
                let mut to: SOCKADDR_IN6 = std::mem::zeroed();
                to.sin6_family = AF_INET6;
                to.sin6_addr.u.Byte = v6.ip().octets();
                GetBestInterfaceEx((&raw const to).cast(), &mut index)
            }
        }
    };
    if found != 0 {
        return None;
    }
    // SAFETY: Windows fills the row that `InterfaceIndex` names.
    let row = unsafe {
        let mut row: MIB_IF_ROW2 = std::mem::zeroed();
        row.InterfaceIndex = index;
        if GetIfEntry2(&mut row) != 0 {
            return None;
        }
        row
    };
    Some(match row.Type {
        IF_TYPE_ETHERNET_CSMACD => Road::Cable,
        IF_TYPE_IEEE80211 => Road::Wifi,
        IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL => Road::Tunnel,
        _ => Road::Unknown,
    })
}

/// The kind of adapter Linux would send to `address` with: the one whose own address the system chooses for it.
#[cfg(target_os = "linux")]
fn adapter(address: SocketAddr) -> Option<Road> {
    let any: SocketAddr = if address.is_ipv4() {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    // Connecting a datagram socket only asks for the route; nothing is sent.
    let socket = std::net::UdpSocket::bind(any).ok()?;
    socket.connect(address).ok()?;
    let own = socket.local_addr().ok()?.ip();
    let name = if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .find(|adapter| adapter.ip() == own)?
        .name;
    let folder = std::path::Path::new("/sys/class/net").join(name);
    // 1 is Ethernet, which Wi-Fi also says it is; WireGuard and other tunnels say something else.
    let ethernet = std::fs::read_to_string(folder.join("type")).ok()?.trim() == "1";
    Some(if !ethernet || folder.join("tun_flags").exists() {
        Road::Tunnel
    } else if folder.join("wireless").exists() {
        Road::Wifi
    } else {
        Road::Cable
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn adapter(_: SocketAddr) -> Option<Road> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(address: &str, kind: &str) -> String {
        format!("candidate:1 1 udp 2122260223 {address} 63860 typ {kind} generation 0 ufrag uyWe")
    }
    fn priority(candidate: &str) -> u32 {
        candidate.split(' ').nth(3).unwrap().parse().unwrap()
    }

    #[test]
    fn a_cable_comes_before_wifi_and_wifi_before_a_vpn_whatever_the_browser_ranked() {
        let of = |road| ranked_by(&line("192.168.1.20", "host"), |_| road).0;
        let ranks =
            [Road::Cable, Road::Wifi, Road::Unknown, Road::Tunnel].map(|road| priority(&of(road)));
        assert!(ranks.windows(2).all(|pair| pair[0] > pair[1]), "{ranks:?}");
        // Even the last of them stays before an address that a check found (type preference 110).
        assert!(ranks[3] > 111 << 24);
        // Nothing but the rank changes.
        assert_eq!(
            of(Road::Cable).replace(&ranks[0].to_string(), "2122260223"),
            line("192.168.1.20", "host")
        );
    }

    #[test]
    fn tailscale_is_a_vpn_whatever_adapter_leads_there() {
        assert_eq!(ranked(&line("100.64.0.8", "host")).1, Some(Road::Tunnel));
        assert_ne!(road("100.128.0.1".parse().unwrap()), Road::Tunnel);
    }

    #[test]
    fn only_an_address_of_the_other_device_is_ranked() {
        for other in [
            line("203.0.113.5", "srflx"),
            line("203.0.113.5", "relay"),
            line("034e559e-9108-499a-8caf-80db7205a3b1.local", "host"),
            line("192.168.1.20", "host").replace(" udp ", " tcp "),
            "candidate:1".into(),
            String::new(),
        ] {
            assert_eq!(ranked(&other), (other.clone(), None));
        }
    }
}
