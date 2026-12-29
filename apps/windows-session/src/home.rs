//! Connections only from this computer's own network (ADR 0109). This computer keeps the rule itself, so neither the server nor
//! a signed-in viewer can lift it: it has no relay and no public socket, and takes no address that is not a private one.
use std::net::{IpAddr, Ipv4Addr};

/// An address that only a computer on this network, or on one joined to it, can have.
fn private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_private() || address.is_link_local(),
        IpAddr::V6(address) => address.is_unique_local() || address.is_unicast_link_local(),
    }
}

/// Whether this rule lets the connection use the viewer's `candidate`, whose hidden name has already been looked up.
pub fn allows(candidate: &str) -> bool {
    let words: Vec<&str> = candidate.split_whitespace().collect();
    words.get(7) == Some(&"host")
        && words.get(6) == Some(&"typ")
        && words
            .get(4)
            .and_then(|address| address.parse().ok())
            .is_some_and(private)
}

/// The viewer's answer without the addresses this rule refuses.
pub fn answer(sdp: &str) -> String {
    sdp.split_inclusive('\n')
        .filter(|line| {
            line.trim_end()
                .strip_prefix("a=")
                .is_none_or(|line| !line.starts_with("candidate:") || allows(line))
        })
        .collect()
}

/// Where this computer listens under the rule: its private addresses only. None: there is no such network now.
pub fn sockets() -> Option<Vec<String>> {
    let sockets: Vec<String> = addresses()
        .into_iter()
        .filter(|address| private((*address).into()))
        .map(|address| format!("{address}:0"))
        .collect();
    (!sockets.is_empty()).then_some(sockets)
}

#[cfg(windows)]
fn addresses() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetIpAddrTable, MIB_IPADDRROW_XP, MIB_IPADDRTABLE,
    };
    let mut size = 0u32;
    // SAFETY: with no buffer Windows only says how much it needs.
    unsafe { GetIpAddrTable(std::ptr::null_mut(), &mut size, 0) };
    // Room for an address that appears meanwhile; u32s, as the table is made of them.
    let mut table = vec![0u32; size as usize / 4 + 64];
    size = (table.len() * 4) as u32;
    // SAFETY: `table` is `size` bytes long and aligned for the table.
    if unsafe { GetIpAddrTable(table.as_mut_ptr().cast::<MIB_IPADDRTABLE>(), &mut size, 0) } != 0 {
        return Vec::new();
    }
    let row = size_of::<MIB_IPADDRROW_XP>() / 4;
    table[1..]
        .chunks_exact(row)
        .take(table[0] as usize)
        .map(|row| Ipv4Addr::from(row[0].to_ne_bytes()))
        .collect()
}
#[cfg(not(windows))]
fn addresses() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|network| match network.ip() {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(address: &str, kind: &str) -> String {
        format!("candidate:1 1 udp 2122260223 {address} 54321 typ {kind} generation 0")
    }

    #[test]
    fn only_private_addresses_of_the_viewer_itself_are_used() {
        for here in [
            "192.168.1.7",
            "10.77.0.1",
            "172.20.1.1",
            "169.254.3.4",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(allows(&line(here, "host")), "{here}");
        }
        for away in [
            "203.0.113.9",
            "100.64.0.1",
            "127.0.0.1",
            "172.32.0.1",
            "2001:db8::1",
            "x.local",
        ] {
            assert!(!allows(&line(away, "host")), "{away}");
        }
        // Seen from outside, or through a relay, whatever address is claimed.
        for kind in ["srflx", "prflx", "relay"] {
            assert!(!allows(&line("192.168.1.7", kind)), "{kind}");
        }
        assert!(!allows("candidate:1 1 udp 1 192.168.1.7"));
        assert!(!allows(""));
    }

    #[test]
    fn an_answer_cannot_bring_other_addresses_along() {
        let sdp = format!(
            "v=0\r\na=ice-ufrag:x\r\na={}\r\na={}\r\na=end-of-candidates\r\n",
            line("192.168.1.7", "host"),
            line("203.0.113.9", "srflx")
        );
        let kept = answer(&sdp);
        assert!(kept.contains("192.168.1.7") && !kept.contains("203.0.113.9"));
        assert!(
            kept.starts_with("v=0\r\na=ice-ufrag:x\r\n")
                && kept.ends_with("a=end-of-candidates\r\n")
        );
    }

    #[test]
    fn this_computer_listens_on_private_addresses_only() {
        assert!(addresses().contains(&Ipv4Addr::LOCALHOST));
        for socket in sockets().unwrap_or_default() {
            let address: std::net::SocketAddr = socket.parse().unwrap();
            assert!(private(address.ip()) && address.port() == 0);
        }
    }
}
