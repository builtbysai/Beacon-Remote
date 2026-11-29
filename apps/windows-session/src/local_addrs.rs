//! The local addresses a peer connection binds, one UDP socket each. Binding only `0.0.0.0` left the WebRTC stack with
//! no usable host candidate (it offered just its public, server-reflexive address), so two computers on the same
//! network or cable sent every frame out to the internet and back: 40–240 ms round trips on the lab cable instead of
//! about 1 ms. Each connected adapter's own IPv4 address gives the viewer a direct path to try first.
use std::net::Ipv4Addr;

/// Whether an adapter address is worth offering as a host candidate.
pub fn usable(address: Ipv4Addr) -> bool {
    !address.is_loopback()
        && !address.is_link_local()
        && !address.is_unspecified()
        && !address.is_broadcast()
        && !address.is_multicast()
}

/// `ip:0` for every usable IPv4 address on a connected adapter, or `0.0.0.0:0` when none can be read.
pub fn udp_bind_addrs() -> Vec<String> {
    let mut found: Vec<Ipv4Addr> = adapter_addresses()
        .into_iter()
        .filter(|address| usable(*address))
        .collect();
    found.sort();
    found.dedup();
    if found.is_empty() {
        return vec!["0.0.0.0:0".to_owned()];
    }
    found
        .into_iter()
        .map(|address| format!("{address}:0"))
        .collect()
}

#[cfg(windows)]
fn adapter_addresses() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{
            GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        },
        NetworkManagement::Ndis::IfOperStatusUp,
        Networking::WinSock::{AF_INET, SOCKADDR_IN},
    };
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    // Grown once if Windows says it needs more; 16 KiB covers typical machines.
    let mut buffer = vec![0u64; 2048];
    for _ in 0..2 {
        let mut size = (buffer.len() * 8) as u32;
        let status = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status == 111 {
            // ERROR_BUFFER_OVERFLOW: retry with the size Windows asked for.
            buffer = vec![0u64; (size as usize).div_ceil(8) + 1];
            continue;
        }
        if status != 0 {
            return Vec::new();
        }
        let mut addresses = Vec::new();
        let mut adapter = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !adapter.is_null() {
            let current = unsafe { &*adapter };
            if current.OperStatus == IfOperStatusUp {
                let mut unicast = current.FirstUnicastAddress;
                while !unicast.is_null() {
                    let entry = unsafe { &*unicast };
                    let socket = entry.Address.lpSockaddr;
                    if !socket.is_null() && unsafe { (*socket).sa_family } == AF_INET {
                        let ipv4 = unsafe { &*(socket as *const SOCKADDR_IN) };
                        let raw = unsafe { ipv4.sin_addr.S_un.S_addr };
                        addresses.push(Ipv4Addr::from(u32::from_be(raw)));
                    }
                    unicast = entry.Next;
                }
            }
            adapter = current.Next;
        }
        return addresses;
    }
    Vec::new()
}

#[cfg(not(windows))]
fn adapter_addresses() -> Vec<Ipv4Addr> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reachable_unicast_addresses_are_offered() {
        assert!(usable(Ipv4Addr::new(10, 77, 0, 2)));
        assert!(usable(Ipv4Addr::new(192, 168, 1, 20)));
        for refused in [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(169, 254, 3, 4),
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            Ipv4Addr::new(224, 0, 0, 251),
        ] {
            assert!(!usable(refused), "{refused}");
        }
    }

    #[test]
    fn this_machine_binds_something() {
        let addrs = udp_bind_addrs();
        assert!(!addrs.is_empty());
        assert!(addrs.iter().all(|a| a.ends_with(":0")));
    }
}
