//! Which way a direct connection takes when several lead to the other device (ADR 0123): cable, then Wi-Fi, then a private
//! network (VPN). The first pair of addresses that answers is final. A browser tries its pairs one after the other, 50 ms
//! apart, and where it names all its addresses it puts a VPN first: 10 of 10 connections went through one between two
//! computers with a cable. So this computer ranks its own addresses and the viewer's, and lets a VPN's address wait.
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

/// How many addresses of a viewer may wait for its answer. They come first, and a computer with many adapters has many.
pub const MAX_WAITING: usize = 64;
/// All addresses of a viewer arrive within this time.
const TOGETHER: Duration = Duration::from_millis(150);
/// How long a VPN's address waits when the viewer is also on a network of this computer.
const NEAR: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Road {
    /// A private network, or the address of one.
    Tunnel,
    /// Another network, or an adapter that is only a program.
    Unknown,
    Wifi,
    Cable,
}

impl Road {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tunnel => "VPN",
            Self::Unknown => "another network",
            Self::Wifi => "Wi-Fi",
            Self::Cable => "cable",
        }
    }
    /// The local preference of RFC 8445, 5.1.2.1. A browser with several addresses starts at 0x7000: a pair counts by
    /// the lower of its two, so this order decides, not the browser's.
    fn preference(self) -> u32 {
        match self {
            Self::Tunnel => 0x3fff,
            Self::Unknown => 0x4fff,
            Self::Wifi => 0x5fff,
            Self::Cable => 0x6fff,
        }
    }
}

struct Adapter {
    address: Ipv4Addr,
    prefix: u8,
    road: Road,
}

/// The ways of one connection.
#[derive(Clone)]
pub struct Roads(Arc<Inner>);
struct Inner {
    adapters: Vec<Adapter>,
    /// The viewer has an address on a cable or Wi-Fi network of this computer.
    near: AtomicBool,
}

impl Roads {
    pub fn here() -> Self {
        Self::with(adapters())
    }
    fn with(adapters: Vec<Adapter>) -> Self {
        Self(Arc::new(Inner {
            adapters,
            near: AtomicBool::new(false),
        }))
    }

    /// This computer's `candidate`, ranked by its adapter.
    pub fn offered(&self, candidate: &str) -> String {
        self.ranked(candidate).0
    }

    /// The viewer's `candidate`, ranked by the way that leads to it, and that way.
    pub fn theirs(&self, candidate: &str) -> (String, Option<Road>) {
        self.ranked(candidate)
    }

    /// Whether the viewer's `candidate`, which has just arrived, waits for its `turn`.
    pub fn waits(&self, candidate: &str) -> bool {
        let road = self.ranked(candidate).1;
        if road >= Some(Road::Wifi) {
            self.0.near.store(true, Ordering::Release);
        }
        road == Some(Road::Tunnel)
    }

    /// Returns when a candidate that waits may be tried.
    pub async fn turn(&self) {
        tokio::time::sleep(TOGETHER).await;
        if self.0.near.load(Ordering::Acquire) {
            tokio::time::sleep(NEAR - TOGETHER).await;
        }
    }

    /// Only an address of a device itself is ranked: what a router or relay stands for keeps its place behind those.
    fn ranked(&self, candidate: &str) -> (String, Option<Road>) {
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
        let road = self.road(address);
        let priority = ((126 << 24) | (road.preference() << 8) | 255).to_string();
        words[3] = &priority;
        (words.join(" "), Some(road))
    }

    fn road(&self, address: IpAddr) -> Road {
        let IpAddr::V4(address) = address else {
            return Road::Unknown;
        };
        // 100.64.0.0/10: Tailscale and its like. A provider's own addresses in it never come from the device itself.
        if address.octets()[0] == 100 && (64..128).contains(&address.octets()[1]) {
            return Road::Tunnel;
        }
        let bits = |address: Ipv4Addr, prefix: u8| {
            u32::from(address)
                .checked_shr(32 - u32::from(prefix.min(32)))
                .unwrap_or(0)
        };
        self.0
            .adapters
            .iter()
            .filter(|adapter| {
                adapter.prefix > 0
                    && bits(adapter.address, adapter.prefix) == bits(address, adapter.prefix)
            })
            .map(|adapter| adapter.road)
            .max()
            .unwrap_or(Road::Unknown)
    }
}

#[cfg(windows)]
fn adapters() -> Vec<Adapter> {
    use windows_sys::Win32::{
        NetworkManagement::{
            IpHelper::{
                GetAdaptersAddresses, GetIfEntry2, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
                GAA_FLAG_SKIP_MULTICAST, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
                IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{AF_INET, SOCKADDR_IN},
    };
    let mut size = 64 * 1024;
    let mut buffer = vec![0u64; size as usize / 8];
    // SAFETY: `buffer` is `size` bytes long and aligned for the list.
    let code = unsafe {
        GetAdaptersAddresses(
            u32::from(AF_INET),
            GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER,
            std::ptr::null(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: the list and what it points to live in `buffer`, which outlives this loop.
    while let Some(adapter) = unsafe { at.as_ref() } {
        at = adapter.Next;
        if adapter.OperStatus != IfOperStatusUp {
            continue;
        }
        let road = match adapter.IfType {
            IF_TYPE_IEEE80211 => Road::Wifi,
            IF_TYPE_ETHERNET_CSMACD => {
                // SAFETY: Windows fills the row that `InterfaceLuid` names. Its first flag says: a real adapter.
                let real = unsafe {
                    let mut row: MIB_IF_ROW2 = std::mem::zeroed();
                    row.InterfaceLuid = adapter.Luid;
                    GetIfEntry2(&mut row) == 0 && row.InterfaceAndOperStatusFlags._bitfield & 1 == 1
                };
                if real {
                    Road::Cable
                } else {
                    Road::Unknown
                }
            }
            _ => Road::Tunnel,
        };
        let mut own = adapter.FirstUnicastAddress;
        // SAFETY: as above; only IPv4 was asked for.
        while let Some(one) = unsafe { own.as_ref() } {
            own = one.Next;
            if one.Address.lpSockaddr.is_null() {
                continue;
            }
            let address = unsafe {
                (*one.Address.lpSockaddr.cast::<SOCKADDR_IN>())
                    .sin_addr
                    .S_un
                    .S_addr
            };
            found.push(Adapter {
                address: Ipv4Addr::from(address.to_ne_bytes()),
                prefix: one.OnLinkPrefixLength,
                road,
            });
        }
    }
    found
}

#[cfg(target_os = "linux")]
fn adapters() -> Vec<Adapter> {
    let road = |name: &str| {
        let folder = std::path::Path::new("/sys/class/net").join(name);
        // 1 is Ethernet, which Wi-Fi also says it is; WireGuard and other tunnels say something else.
        let ethernet =
            std::fs::read_to_string(folder.join("type")).is_ok_and(|kind| kind.trim() == "1");
        if !ethernet || folder.join("tun_flags").exists() {
            Road::Tunnel
        } else if folder.join("wireless").exists() {
            Road::Wifi
        } else if folder.join("device").exists() {
            Road::Cable
        } else {
            Road::Unknown
        }
    };
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|network| match &network.addr {
            if_addrs::IfAddr::V4(v4) => Some(Adapter {
                address: v4.ip,
                prefix: u32::from(v4.netmask).count_ones() as u8,
                road: road(&network.name),
            }),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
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
    fn roads() -> Roads {
        let on = |address: &str, prefix, road| Adapter {
            address: address.parse().unwrap(),
            prefix,
            road,
        };
        Roads::with(vec![
            on("100.64.0.8", 32, Road::Tunnel),
            on("10.8.0.2", 24, Road::Tunnel),
            on("192.168.56.1", 24, Road::Unknown),
            on("192.168.7.23", 24, Road::Wifi),
            on("10.77.0.2", 24, Road::Cable),
        ])
    }

    #[test]
    fn a_cable_comes_before_wifi_and_wifi_before_a_vpn_whatever_the_browser_ranked() {
        let of = |address: &str| priority(&roads().theirs(&line(address, "host")).0);
        let ranks = ["10.77.0.1", "192.168.7.20", "172.20.0.1", "100.64.0.7"].map(of);
        assert!(ranks.windows(2).all(|pair| pair[0] > pair[1]), "{ranks:?}");
        assert_eq!(of("10.8.0.9"), ranks[3]);
        // Below what a browser with several addresses gives its own, so that the order here decides.
        assert!(ranks[0] < (126 << 24) | (0x7000 << 8));
        // Even the last of them stays before an address that a check found (type preference 110).
        assert!(ranks[3] > 111 << 24);
        // Nothing but the rank changes, and this computer's own addresses are ranked the same way.
        assert_eq!(
            roads()
                .offered(&line("10.77.0.2", "host"))
                .replace(&ranks[0].to_string(), "2122260223"),
            line("10.77.0.2", "host")
        );
    }

    #[test]
    fn only_an_address_of_the_other_device_is_ranked() {
        for other in [
            line("203.0.113.5", "srflx"),
            line("203.0.113.5", "relay"),
            line("034e559e-9108-499a-8caf-80db7205a3b1.local", "host"),
            line("192.168.7.20", "host").replace(" udp ", " tcp "),
            "candidate:1".into(),
            String::new(),
        ] {
            assert_eq!(roads().theirs(&other), (other.clone(), None));
            assert!(!roads().waits(&other));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_vpn_waits_long_only_when_the_viewer_is_on_a_network_of_this_computer() {
        for (other, wait) in [
            ("192.168.7.20", NEAR),
            ("10.77.0.1", NEAR),
            ("172.20.0.1", TOGETHER),
        ] {
            let roads = roads();
            assert!(roads.waits(&line("100.64.0.7", "host")));
            assert!(!roads.waits(&line(other, "host")));
            let started = tokio::time::Instant::now();
            roads.turn().await;
            assert_eq!(started.elapsed(), wait, "{other}");
        }
    }

    #[test]
    fn this_computer_knows_its_own_adapters() {
        // Loopback is always there, and nothing that leads anywhere.
        let roads = Roads::here();
        assert!(roads
            .0
            .adapters
            .iter()
            .any(|adapter| adapter.address.is_loopback()));
        assert!(!roads.waits(&line("203.0.113.5", "host")));
    }
}
