//! A link between two devices of one account (ADR 0119): what each side shows, and what it checks. Both know the other's
//! key before the link, from a connection their owner had with it. The server only introduces them, so nothing it says
//! about a key counts.

use crate::peer_identity::{self as identity, Delegation, Problem, Role, Statement, WireProof};
use ed25519_dalek::SigningKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Sends,
    Receives,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Sends => Self::Receives,
            Self::Receives => Self::Sends,
        }
    }
    fn role(self) -> Role {
        match self {
            Self::Sends => Role::LinkFrom,
            Self::Receives => Role::LinkTo,
        }
    }
}

/// One link as this device knows it: nothing here comes from the other side or the server, except the other's nonce.
pub struct Link<'a> {
    /// The order's random number, from the owner's page.
    pub id: &'a str,
    /// Which attempt this is: a link that broke is made anew.
    pub attempt: u64,
    pub side: Side,
    pub other_key: &'a [u8; 32],
}

impl Link<'_> {
    /// What this side sends beside its offer or answer, over the nonce the other side chose.
    pub fn show(
        &self,
        session_key: &SigningKey,
        delegation: &Delegation,
        delegation_signature: &str,
        sdp: &str,
        their_nonce: &str,
        now_ms: u64,
    ) -> Option<WireProof> {
        if delegation.session_id != self.id {
            return None;
        }
        identity::proof(
            session_key,
            delegation,
            delegation_signature,
            self.side.role(),
            self.attempt,
            sdp,
            their_nonce.to_owned(),
            now_ms,
        )
    }

    /// Whether the other side is the device the order names, on this link, now, behind exactly this connection.
    pub fn check(
        &self,
        proof: &WireProof,
        sdp: &str,
        my_nonce: &str,
        now_ms: u64,
    ) -> Result<(), Problem> {
        let delegation = Delegation {
            session_id: self.id.to_owned(),
            session_key: proof.delegation.session_key.clone(),
            expires_at_ms: proof.delegation.expires_at_ms,
        };
        identity::verify_delegation(
            self.other_key,
            &delegation,
            &proof.delegation.signature,
            now_ms,
        )?;
        let session_key = identity::public_key(&delegation.session_key)?;
        let statement = Statement {
            session_id: self.id.to_owned(),
            generation: self.attempt,
            role: self.side.other().role(),
            fingerprint: identity::sdp_fingerprint(sdp).ok_or(Problem::Malformed)?,
            nonce: my_nonce.to_owned(),
            expires_at_ms: proof.statement.expires_at_ms,
        };
        identity::verify(&session_key, &statement, &proof.statement.signature, now_ms)
    }

    /// Whether a proof that `check` refused still comes from the device the order names: an answer to an earlier attempt,
    /// say, that arrived late. It opens nothing; it only tells a stranger from a misunderstanding.
    pub fn is_the_other(&self, proof: &WireProof, now_ms: u64) -> bool {
        let delegation = Delegation {
            session_id: self.id.to_owned(),
            session_key: proof.delegation.session_key.clone(),
            expires_at_ms: proof.delegation.expires_at_ms,
        };
        identity::verify_delegation(
            self.other_key,
            &delegation,
            &proof.delegation.signature,
            now_ms,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "3b0c1b54-6f7e-4a53-9f58-0d6c1c1f0a11";
    const OTHER_ID: &str = "3b0c1b54-6f7e-4a53-9f58-0d6c1c1f0a12";
    const NONCE: &str = "receiver-chose-this-one";
    const NOW: u64 = 1_800_000_000_000;

    fn sdp(byte: u8) -> String {
        let print = vec![format!("{byte:02X}"); 32].join(":");
        format!("v=0\r\na=fingerprint:sha-256 {print}\r\n")
    }

    struct Device {
        machine: SigningKey,
        session: SigningKey,
    }
    impl Device {
        fn new(seed: u8) -> Self {
            Self {
                machine: SigningKey::from_bytes(&[seed; 32]),
                session: SigningKey::from_bytes(&[seed + 100; 32]),
            }
        }
        fn key(&self) -> [u8; 32] {
            self.machine.verifying_key().to_bytes()
        }
        fn shows(&self, link: &Link, nonce: &str, now: u64) -> WireProof {
            let (delegation, signature) =
                identity::delegate(&self.machine, &self.session, link.id, now + 60_000).unwrap();
            link.show(&self.session, &delegation, &signature, &sdp(7), nonce, now)
                .unwrap()
        }
    }
    fn link<'a>(id: &'a str, side: Side, other_key: &'a [u8; 32]) -> Link<'a> {
        Link {
            id,
            attempt: 1,
            side,
            other_key,
        }
    }

    #[test]
    fn two_devices_that_know_each_other_accept_each_other_in_both_directions() {
        let (a, b) = (Device::new(1), Device::new(2));
        let (a_key, b_key) = (a.key(), b.key());
        let (sends, receives) = (
            link(ID, Side::Sends, &b_key),
            link(ID, Side::Receives, &a_key),
        );
        let shown = a.shows(&sends, NONCE, NOW);
        assert_eq!(receives.check(&shown, &sdp(7), NONCE, NOW), Ok(()));
        // As it travels: nothing is lost on the way, and nothing may be added.
        let text = serde_json::to_string(&shown).unwrap();
        assert_eq!(serde_json::from_str::<WireProof>(&text).unwrap(), shown);
        assert!(
            serde_json::from_str::<WireProof>(&text.replacen('{', "{\"key\":\"x\",", 1)).is_err()
        );
        let back = b.shows(&receives, "sender-chose-this-one", NOW);
        assert_eq!(
            sends.check(&back, &sdp(7), "sender-chose-this-one", NOW),
            Ok(())
        );
    }

    #[test]
    fn a_stranger_another_link_a_swapped_connection_and_an_old_proof_are_refused() {
        let (a, b, stranger) = (Device::new(1), Device::new(2), Device::new(3));
        let (a_key, b_key) = (a.key(), b.key());
        let (sends, receives) = (
            link(ID, Side::Sends, &b_key),
            link(ID, Side::Receives, &a_key),
        );
        let shown = a.shows(&sends, NONCE, NOW);
        let refused = |proof: &WireProof, sdp: &str, nonce: &str, now| {
            assert!(receives.check(proof, sdp, nonce, now).is_err());
        };
        refused(&stranger.shows(&sends, NONCE, NOW), &sdp(7), NONCE, NOW);
        refused(
            &a.shows(&link(OTHER_ID, Side::Sends, &b_key), NONCE, NOW),
            &sdp(7),
            NONCE,
            NOW,
        );
        // The server put its own connection in the middle.
        refused(&shown, &sdp(8), NONCE, NOW);
        // Played again: another nonce, another attempt, later.
        refused(&shown, &sdp(7), "receiver-chose-another", NOW);
        let later = Link {
            attempt: 2,
            ..link(ID, Side::Receives, &a_key)
        };
        assert!(later.check(&shown, &sdp(7), NONCE, NOW).is_err());
        refused(&shown, &sdp(7), NONCE, NOW + 10 * 60_000);
        // Its own proof sent back to it, or both claiming to receive.
        let mirror = link(ID, Side::Sends, &a_key);
        assert!(mirror.check(&shown, &sdp(7), NONCE, NOW).is_err());
    }

    #[test]
    fn a_proof_for_a_session_never_opens_a_link() {
        let (a, b) = (Device::new(1), Device::new(2));
        let (a_key, _) = (a.key(), b.key());
        let (delegation, signature) =
            identity::delegate(&a.machine, &a.session, ID, NOW + 60_000).unwrap();
        for role in [Role::Host, Role::Viewer] {
            let proof = identity::proof(
                &a.session,
                &delegation,
                &signature,
                role,
                1,
                &sdp(7),
                NONCE.to_owned(),
                NOW,
            )
            .unwrap();
            for side in [Side::Sends, Side::Receives] {
                assert!(link(ID, side, &a_key)
                    .check(&proof, &sdp(7), NONCE, NOW)
                    .is_err());
            }
        }
    }
}
