/// A pairing link (`beaconremote://pair?code=…&server=…`) or the address the workspace shows for a new device
/// (`https://server/add#AB3K-9PQ2`, ADR 0088), pasted into the code box: the server it names, if any, and the code. `None`
/// for anything else, including a plain code.
pub fn pairing_link(typed: &str) -> Option<(Option<String>, String)> {
    let typed = typed.trim();
    // Typed from the other screen, the address has no scheme.
    let url = if typed.contains("/add#") && !typed.contains("://") {
        reqwest::Url::parse(&format!("https://{typed}"))
    } else {
        reqwest::Url::parse(typed)
    }
    .ok()?;
    if matches!(url.scheme(), "https" | "http") && url.path() == "/add" && url.has_host() {
        let code = url.fragment()?;
        return (code.len() == 9
            && code.bytes().enumerate().all(|(at, byte)| {
                if at == 4 {
                    byte == b'-'
                } else {
                    byte.is_ascii_alphanumeric()
                }
            }))
        .then(|| (Some(url.origin().ascii_serialization()), code.to_owned()));
    }
    if url.scheme() != "beaconremote" || url.host_str() != Some("pair") {
        return None;
    }
    let mut code = None;
    let mut server = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" if !value.is_empty() && value.len() <= 64 => code = Some(value.into_owned()),
            "server" if !value.is_empty() && value.len() <= 2048 => {
                server = Some(value.into_owned())
            }
            _ => {}
        }
    }
    code.map(|code| (server, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_link_gives_its_server_and_code_and_nothing_else_does() {
        assert_eq!(
            pairing_link(
                "beaconremote://pair?code=AB3K-9PQ2&server=https%3A%2F%2Fremote.example.com"
            ),
            Some((
                Some("https://remote.example.com".to_string()),
                "AB3K-9PQ2".to_string()
            ))
        );
        assert_eq!(
            pairing_link("  beaconremote://pair?code=AB3K-9PQ2  "),
            Some((None, "AB3K-9PQ2".to_string()))
        );
        for address in [
            "https://remote.example.com/add#AB3K-9PQ2",
            " remote.example.com/add#AB3K-9PQ2 ",
        ] {
            assert_eq!(
                pairing_link(address),
                Some((
                    Some("https://remote.example.com".to_string()),
                    "AB3K-9PQ2".to_string()
                ))
            );
        }
        for not_a_link in [
            "AB3K-9PQ2",
            "https://remote.example.com/add",
            "https://remote.example.com/add#login=abcd",
            "https://remote.example.com/other#AB3K-9PQ2",
            "ftp://remote.example.com/add#AB3K-9PQ2",
            "",
            "https://remote.example.com/pair?code=AB3K-9PQ2",
            "beaconremote://other?code=AB3K-9PQ2",
            "beaconremote://pair?server=https%3A%2F%2Fx",
            "beaconremote://pair?code=",
            "not a url",
        ] {
            assert_eq!(pairing_link(not_a_link), None, "{not_a_link:?}");
        }
        // An absurdly long value is ignored, not copied into a box.
        assert_eq!(
            pairing_link(&format!("beaconremote://pair?code={}", "A".repeat(100))),
            None
        );
    }
}
