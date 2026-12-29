//! A browser hides its local address behind a random name ("<uuid>.local"). Windows' own multicast DNS looks it up: it has its
//! firewall rules and asks on every adapter. The WebRTC stack's own lookup has neither, and its listening port makes
//! Windows ask the person about the firewall in the middle of their first session.
use std::{net::IpAddr, time::Duration};

/// How many names of one viewer are looked up.
pub const MAX_LOOKUPS: usize = 4;

/// The random name a browser puts in place of its own local address, if `candidate` has one.
pub fn hidden_name(candidate: &str) -> Option<&str> {
    let name = candidate.split_whitespace().nth(4)?;
    let id = name.strip_suffix(".local")?;
    (id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()).then_some(name)
}

/// `candidate` with `address` in place of its hidden name, if a viewer on this network could have that address.
fn revealed(candidate: &str, address: IpAddr) -> Option<String> {
    let name = hidden_name(candidate)?;
    if address.is_loopback() || address.is_unspecified() || address.is_multicast() {
        return None;
    }
    Some(candidate.replacen(name, &address.to_string(), 1))
}

/// `candidate` with the address behind its hidden name. Without it this computer cannot send to the viewer first, so its
/// firewall drops the viewer's direct packets and two computers on one network connect through the internet.
pub async fn look_up(candidate: &str) -> Option<String> {
    let name = hidden_name(candidate)?.to_owned();
    let addresses =
        tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((name, 9)))
            .await
            .ok()?
            .ok()?;
    // A browser's name stands for one address; take IPv4 first, as this connection's sockets are.
    addresses
        .map(|address| address.ip())
        .find(IpAddr::is_ipv4)
        .and_then(|address| revealed(candidate, address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_browsers_hidden_address_is_looked_up_and_replaced() {
        let line = |address: &str| {
            format!("candidate:1 1 udp 2113937151 {address} 63860 typ host generation 0 ufrag uyWe")
        };
        let hidden = line("034e559e-9108-499a-8caf-80db7205a3b1.local");
        assert_eq!(
            revealed(&hidden, "192.168.1.20".parse().unwrap()),
            Some(line("192.168.1.20"))
        );
        for address in ["127.0.0.1", "0.0.0.0", "224.0.0.251"] {
            assert_eq!(revealed(&hidden, address.parse().unwrap()), None);
        }
        for name in [
            "192.168.1.20",
            "printer.local",
            "034e559e-9108-499a-8caf-80db7205a3b1.example.com",
            "034e559e910849 9a8caf80db7205a3b1.local",
            ".local",
        ] {
            assert_eq!(hidden_name(&line(name)), None, "{name}");
        }
        assert_eq!(hidden_name("candidate:1"), None);
    }
}
