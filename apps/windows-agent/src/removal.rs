//! The signed order that removes Beacon Remote from this computer (ADR 0081). No HTTP status and no unsigned answer ever
//! does. An order answers one request: it repeats the nonce that request carried, so one that was recorded is useless,
//! and it names this computer, this component and the component's own key, so one for another computer is too.
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;

/// Answers that carry an order are small; anything longer is not one.
pub(crate) const MAX_ANSWER: usize = 4096;

/// The public half of the server's REMOVAL_SIGNING_KEY. Like the update feed's key it can only change with new programs,
/// so more than one may stand here during a change of key.
const SERVERS: &[(&str, [u8; 32])] = &[(
    "https://remote.builtbysai.com",
    [
        0x93, 0x49, 0x1d, 0xaa, 0xf7, 0xc5, 0xa8, 0x62, 0x41, 0x59, 0xe1, 0xb5, 0x83, 0xbe, 0xf5,
        0xcd, 0x9f, 0xab, 0x1e, 0xed, 0xa9, 0xdd, 0x34, 0x08, 0x66, 0xf5, 0xdf, 0xe7, 0xaf, 0x4b,
        0x6b, 0x38,
    ],
)];
/// For a development server on this computer itself, whose key is in the source (apps/backend/src/removal-order.ts).
const LOOPBACK: [u8; 32] = [
    0xef, 0xb7, 0xd1, 0x0c, 0x0c, 0xd1, 0x1a, 0x04, 0x2d, 0x34, 0x65, 0x9e, 0x6d, 0xb9, 0xd2, 0xc8,
    0x25, 0xa6, 0x59, 0xaa, 0x06, 0x8a, 0x12, 0x72, 0xdd, 0x26, 0xa8, 0x26, 0x9f, 0xfe, 0x04, 0x26,
];

fn built_in(server: &reqwest::Url) -> impl Iterator<Item = &'static [u8; 32]> {
    let origin = server.origin().ascii_serialization();
    let loopback = matches!(server.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    SERVERS
        .iter()
        .filter(move |(server, _)| *server == origin)
        .map(|(_, key)| key)
        .chain(loopback.then_some(&LOOPBACK))
}

/// Next to a component's own state: the key of a self-hosted server.
pub(crate) const SERVER_KEY: &str = "removal.server";

/// A self-hosted server's key is not in the programs. It is asked for once, over the same connection that pairing already
/// trusts, kept, and never replaced: from then on only that key counts.
#[derive(Default)]
pub(crate) struct ServerKey {
    kept: Option<[u8; 32]>,
    next: Option<std::time::Instant>,
}
impl ServerKey {
    pub(crate) fn kept(bytes: Option<Vec<u8>>) -> Self {
        Self {
            kept: bytes.and_then(|bytes| bytes.try_into().ok()),
            next: None,
        }
    }
    pub(crate) fn get(&self) -> Option<&[u8; 32]> {
        self.kept.as_ref()
    }
    /// After an answer that accepted this component. `keep` stores the key; one that could not be stored is not used.
    pub(crate) fn learn(
        &mut self,
        http: &reqwest::blocking::Client,
        server: &reqwest::Url,
        keep: impl FnOnce(&[u8]) -> bool,
    ) {
        let now = std::time::Instant::now();
        if self.kept.is_some()
            || self.next.is_some_and(|next| now < next)
            || built_in(server).next().is_some()
        {
            return;
        }
        self.next = Some(now + std::time::Duration::from_secs(600));
        let ask = || -> Option<[u8; 32]> {
            let answer = http
                .get(server.join("/api/removal-key").ok()?)
                .send()
                .ok()?;
            let answer: Value = serde_json::from_slice(&read_answer(answer)?).ok()?;
            let key = STANDARD.decode(answer["publicKey"].as_str()?).ok()?;
            let key = key.try_into().ok()?;
            VerifyingKey::from_bytes(&key).ok().map(|_| key)
        };
        self.kept = ask().filter(|key| keep(key));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Component {
    Host,
    #[cfg_attr(not(windows), allow(dead_code))]
    Signin,
    #[cfg_attr(not(windows), allow(dead_code))]
    Boot,
}
impl Component {
    fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Signin => "signin",
            Self::Boot => "boot",
        }
    }
}

/// The request an order has to answer.
#[derive(Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub server: &'a reqwest::Url,
    pub component: Component,
    pub machine: &'a str,
    pub key: &'a VerifyingKey,
    pub nonce: &'a str,
    /// For a server whose key is not in the programs.
    pub server_key: Option<&'a [u8; 32]>,
}

impl Asked<'_> {
    /// Whether this answer orders the removal. Its HTTP status is not looked at, here or by any caller.
    pub(crate) fn ordered(&self, answer: &[u8]) -> bool {
        answer.len() <= MAX_ANSWER
            && serde_json::from_slice::<Value>(answer).is_ok_and(|value| self.ordered_in(&value))
    }

    pub(crate) fn ordered_in(&self, answer: &Value) -> bool {
        let origin = self.server.origin().ascii_serialization();
        let mut known = built_in(self.server).peekable();
        if known.peek().is_none() {
            return self
                .server_key
                .is_some_and(|key| self.signed(answer, &origin, key));
        }
        known.any(|key| self.signed(answer, &origin, key))
    }

    fn signed(&self, answer: &Value, origin: &str, key: &[u8; 32]) -> bool {
        let order = &answer["removal"];
        if order["version"] != 1 {
            return false;
        }
        let (Some(requested), Some(signature), Ok(key)) = (
            order["requestedAt"].as_u64(),
            order["signature"].as_str(),
            VerifyingKey::from_bytes(key),
        ) else {
            return false;
        };
        let Some(signature) = STANDARD
            .decode(signature)
            .ok()
            .and_then(|bytes| Signature::from_slice(&bytes).ok())
        else {
            return false;
        };
        let message = format!(
            "beacon-remote:removal-order:v1\n{origin}\n{}\n{}\n{}\n{}\n{requested}",
            self.component.name(),
            self.machine,
            STANDARD.encode(self.key.as_bytes()),
            self.nonce,
        );
        key.verify_strict(message.as_bytes(), &signature).is_ok()
    }
}

/// Reads an answer up to the size an order may have; `None` if it is longer or breaks off.
pub(crate) fn read_answer(response: reqwest::blocking::Response) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    response
        .take(MAX_ANSWER as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_ANSWER).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        origin: String,
        component: String,
        machine_id: String,
        component_hex: String,
        request_nonce: String,
        answer: Value,
    }

    fn vectors() -> Vec<Vector> {
        serde_json::from_str(include_str!(
            "../../../packages/protocol/test-vectors/removal-order-v1.json"
        ))
        .unwrap()
    }
    fn component(name: &str) -> Component {
        [Component::Host, Component::Signin, Component::Boot]
            .into_iter()
            .find(|component| component.name() == name)
            .unwrap()
    }
    fn key(hex: &str) -> VerifyingKey {
        let bytes: Vec<u8> = (0..32)
            .map(|at| u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).unwrap())
            .collect();
        VerifyingKey::from_bytes(&bytes.try_into().unwrap()).unwrap()
    }

    #[test]
    fn the_servers_orders_are_understood_and_hold_for_one_request_of_one_component() {
        let all = vectors();
        assert_eq!(all.len(), 3);
        for vector in &all {
            let server = reqwest::Url::parse(&vector.origin).unwrap();
            let own = key(&vector.component_hex);
            let asked = Asked {
                server: &server,
                component: component(&vector.component),
                machine: &vector.machine_id,
                key: &own,
                nonce: &vector.request_nonce,
                server_key: None,
            };
            assert!(asked.ordered(vector.answer.to_string().as_bytes()));
            // A recorded order against the next request.
            let nonce = uuid::Uuid::new_v4().to_string();
            assert!(!Asked {
                nonce: &nonce,
                ..asked
            }
            .ordered_in(&vector.answer));
            // Another computer, another installation of the same computer, another server.
            let other = uuid::Uuid::new_v4().to_string();
            assert!(!Asked {
                machine: &other,
                ..asked
            }
            .ordered_in(&vector.answer));
            let fresh = ed25519_dalek::SigningKey::from_bytes(&[7; 32]).verifying_key();
            assert!(!Asked {
                key: &fresh,
                ..asked
            }
            .ordered_in(&vector.answer));
            for origin in [
                "http://127.0.0.1:9",
                "https://127.0.0.1.example.test",
                "https://remote.builtbysai.com",
            ] {
                let server = reqwest::Url::parse(origin).unwrap();
                assert!(!Asked {
                    server: &server,
                    ..asked
                }
                .ordered_in(&vector.answer));
            }
            // The order for one component means nothing to the others.
            for sibling in all
                .iter()
                .filter(|other| other.component != vector.component)
            {
                assert!(!asked.ordered_in(&sibling.answer));
            }
        }
    }

    #[test]
    fn nothing_unsigned_or_changed_is_an_order() {
        let vector = &vectors()[0];
        let server = reqwest::Url::parse(&vector.origin).unwrap();
        let own = key(&vector.component_hex);
        let asked = Asked {
            server: &server,
            component: component(&vector.component),
            machine: &vector.machine_id,
            key: &own,
            nonce: &vector.request_nonce,
            server_key: None,
        };
        // What the server said to programs from before, a proxy's error page, and nothing at all.
        for answer in [
            r#"{"ok":true,"uninstall":true}"#,
            r#"{"error":"This computer was removed","removed":true}"#,
            "<html>410 Gone</html>",
            "",
            r#"{"removal":true}"#,
            r#"{"removal":{"version":1,"requestedAt":1,"signature":""}}"#,
        ] {
            assert!(!asked.ordered(answer.as_bytes()), "{answer}");
        }
        for (field, value) in [
            ("version", Value::from(2)),
            ("requestedAt", Value::from(1)),
            ("signature", Value::from(STANDARD.encode([0u8; 64]))),
        ] {
            let mut changed = vector.answer.clone();
            changed["removal"][field] = value;
            assert!(!asked.ordered_in(&changed), "{field}");
        }
        let mut long = vector.answer.clone();
        long["padding"] = Value::from("x".repeat(MAX_ANSWER));
        assert!(!asked.ordered(long.to_string().as_bytes()));
    }

    #[test]
    fn a_self_hosted_servers_kept_key_counts_there_and_nowhere_else() {
        use ed25519_dalek::{Signer, SigningKey};
        let home = SigningKey::from_bytes(&[9; 32]);
        let own = SigningKey::from_bytes(&[3; 32]).verifying_key();
        let kept = home.verifying_key().to_bytes();
        let answer = |origin: &str| {
            let message = format!(
                "beacon-remote:removal-order:v1\n{origin}\nhost\nm\n{}\nn\n5",
                STANDARD.encode(own.as_bytes())
            );
            serde_json::json!({"removal": {"version": 1, "requestedAt": 5,
                "signature": STANDARD.encode(home.sign(message.as_bytes()).to_bytes())}})
        };
        let ordered = |origin: &str, server_key: Option<&[u8; 32]>| {
            Asked {
                server: &reqwest::Url::parse(origin).unwrap(),
                component: Component::Host,
                machine: "m",
                key: &own,
                nonce: "n",
                server_key,
            }
            .ordered_in(&answer(origin))
        };
        assert!(ordered("https://home.example.test", Some(&kept)));
        assert!(!ordered("https://home.example.test", None));
        assert!(!ordered("https://home.example.test", Some(&LOOPBACK)));
        // Where the programs carry the key, a kept one changes nothing.
        assert!(!ordered("https://remote.builtbysai.com", Some(&kept)));
        assert!(!ordered("http://127.0.0.1:5176", Some(&kept)));
        assert_eq!(ServerKey::kept(Some(vec![1; 31])).get(), None);
        assert_eq!(ServerKey::kept(Some(kept.to_vec())).get(), Some(&kept));
    }
}
