//! A neighbour that looks (ADR 0128): asked by the server, for the owner, whether one of the owner's other computers
//! still answers on this network. It looks only at the addresses this computer already knows for that computer's
//! network cards, asks each of them once, and says one word. It searches nothing and sends no address anywhere.

use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

/// What it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Its network card answered just now.
    Answers,
    /// It was known on this network, and nothing answered.
    Silent,
    /// This computer knows no address of it, so it cannot tell.
    Unknown,
}

impl Seen {
    pub fn word(self) -> &'static str {
        match self {
            Seen::Answers => "answers",
            Seen::Silent => "silent",
            Seen::Unknown => "unknown",
        }
    }
}

/// From how many of its addresses this computer knew, and how many answered.
pub fn verdict(known: usize, answered: usize) -> Seen {
    if answered > 0 {
        Seen::Answers
    } else if known > 0 {
        Seen::Silent
    } else {
        Seen::Unknown
    }
}

/// "AA:BB:CC:DD:EE:FF" as bytes; anything else is none.
pub fn mac_bytes(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut bytes = [0u8; 6];
    for (byte, part) in bytes.iter_mut().zip(parts) {
        if part.len() != 2 {
            return None;
        }
        *byte = u8::from_str_radix(part, 16).ok()?;
    }
    Some(bytes)
}

/// At most this many of its addresses are asked: each can take a few seconds when nothing answers.
const MOST_ASKED: usize = 8;

/// Looks for a computer with these network cards on this computer's own networks.
#[cfg(windows)]
pub fn look(macs: &[String]) -> Seen {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIpNetTable2, ResolveIpNetEntry2, SendARP, MIB_IPNET_ROW2, MIB_IPNET_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    const ACCESS_DENIED: u32 = 5;
    let wanted: Vec<[u8; 6]> = macs
        .iter()
        .filter_map(|mac| mac_bytes(mac))
        .take(4)
        .collect();
    if wanted.is_empty() {
        return Seen::Unknown;
    }
    // Only the neighbours this computer already knows: no request goes to any address it did not know for them.
    let mut rows: Vec<MIB_IPNET_ROW2> = Vec::new();
    let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIpNetTable2(AF_INET, &mut table) } != 0 || table.is_null() {
        return Seen::Unknown;
    }
    unsafe {
        let count = (*table).NumEntries as usize;
        let first = std::ptr::addr_of!((*table).Table).cast::<MIB_IPNET_ROW2>();
        for index in 0..count {
            let row = *first.add(index);
            let ipv4 = row.Address.Ipv4.sin_addr.S_un.S_addr;
            if row.PhysicalAddressLength == 6
                && ipv4 != 0
                && wanted.iter().any(|mac| row.PhysicalAddress[..6] == mac[..])
                && !rows
                    .iter()
                    .any(|kept| kept.Address.Ipv4.sin_addr.S_un.S_addr == ipv4)
                && rows.len() < MOST_ASKED
            {
                rows.push(row);
            }
        }
        FreeMibTable(table.cast());
    }
    let known = rows.len();
    let answered = rows
        .into_iter()
        .filter(|row| {
            // A fresh question on the wire, not the answer remembered from before.
            let mut asked = *row;
            match unsafe { ResolveIpNetEntry2(&mut asked, std::ptr::null()) } {
                0 => {
                    asked.PhysicalAddressLength == 6
                        && wanted
                            .iter()
                            .any(|mac| asked.PhysicalAddress[..6] == mac[..])
                }
                ACCESS_DENIED => {
                    let mut found = [0u8; 8];
                    let mut length = found.len() as u32;
                    let ipv4 = unsafe { row.Address.Ipv4.sin_addr.S_un.S_addr };
                    let status =
                        unsafe { SendARP(ipv4, 0, found.as_mut_ptr().cast(), &mut length) };
                    status == 0 && length >= 6 && wanted.iter().any(|mac| found[..6] == mac[..])
                }
                _ => false,
            }
        })
        .count();
    verdict(known, answered)
}
#[cfg(not(windows))]
pub fn look(_macs: &[String]) -> Seen {
    Seen::Unknown
}

/// The signed answer to one question, as the server checks it.
pub fn answer_message(
    machine: &str,
    timestamp: u64,
    nonce: &str,
    look: &str,
    seen: Seen,
) -> String {
    format!(
        "beacon-remote:look-answer:v1\n{machine}\n{timestamp}\n{nonce}\n{look}\n{}",
        seen.word()
    )
}

/// Looks and answers on a thread of its own, so presence goes on meanwhile. Nothing depends on the answer arriving.
pub fn answer_in_background(
    client: reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
    look_id: &str,
    macs: Vec<String>,
) {
    let (Ok(url), Ok(look_id)) = (
        server.join("/api/agent/look"),
        uuid::Uuid::parse_str(look_id),
    ) else {
        return;
    };
    let (machine, key) = (machine.to_owned(), key.clone());
    std::thread::spawn(move || {
        let seen = look(&macs);
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        let timestamp = now.as_millis() as u64;
        let nonce = uuid::Uuid::new_v4().to_string();
        let look_id = look_id.to_string();
        let message = answer_message(&machine, timestamp, &nonce, &look_id, seen);
        let _ = client
            .post(url)
            .json(&json!({
                "version": 1, "machineId": machine, "timestamp": timestamp, "nonce": nonce,
                "look": look_id, "answer": seen.word(),
                "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
            }))
            .send();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_counts_over_silence_and_nothing_known_is_unknown() {
        assert_eq!(verdict(2, 1), Seen::Answers);
        assert_eq!(verdict(2, 0), Seen::Silent);
        assert_eq!(verdict(0, 0), Seen::Unknown);
    }

    #[test]
    fn only_a_plain_hardware_address_is_read() {
        assert_eq!(
            mac_bytes("AA:bb:0C:DD:EE:01"),
            Some([0xAA, 0xBB, 0x0C, 0xDD, 0xEE, 0x01])
        );
        for bad in [
            "",
            "AA:BB:CC:DD:EE",
            "AA:BB:CC:DD:EE:FF:00",
            "AAA:B:CC:DD:EE:FF",
            "GG:BB:CC:DD:EE:FF",
        ] {
            assert_eq!(mac_bytes(bad), None, "{bad}");
        }
        assert_eq!(look(&["not an address".into()]), Seen::Unknown);
    }

    #[test]
    fn the_answer_is_signed_as_the_server_reads_it() {
        assert_eq!(
            answer_message("m", 7, "n", "l", Seen::Silent),
            "beacon-remote:look-answer:v1\nm\n7\nn\nl\nsilent"
        );
    }

    /// On Windows: a card nobody has is unknown, and a neighbour this computer knows is found and asked.
    #[cfg(windows)]
    #[test]
    fn a_card_nobody_has_is_unknown_and_a_known_neighbour_is_asked() {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            FreeMibTable, GetIpNetTable2, MIB_IPNET_ROW2, MIB_IPNET_TABLE2,
        };
        use windows_sys::Win32::Networking::WinSock::{NlnsReachable, AF_INET};
        assert_eq!(look(&["02:00:5E:10:00:01".into()]), Seen::Unknown);
        let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
        assert_eq!(unsafe { GetIpNetTable2(AF_INET, &mut table) }, 0);
        let mut neighbour = None;
        unsafe {
            let first = std::ptr::addr_of!((*table).Table).cast::<MIB_IPNET_ROW2>();
            for index in 0..(*table).NumEntries as usize {
                let row = *first.add(index);
                let mac = &row.PhysicalAddress[..6];
                if row.State == NlnsReachable
                    && row.PhysicalAddressLength == 6
                    && mac[0] & 1 == 0
                    && mac.iter().any(|byte| *byte != 0)
                {
                    neighbour = Some(
                        mac.iter()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join(":"),
                    );
                    break;
                }
            }
            FreeMibTable(table.cast());
        }
        // A machine that has talked to nobody on its network has nothing to find.
        if let Some(mac) = neighbour {
            let seen = look(std::slice::from_ref(&mac));
            println!("{mac}: {seen:?}");
            assert_ne!(seen, Seen::Unknown);
        }
    }
}
