//! The browsers this computer lets in unattended (ADR 0078). One empty protected file per browser, named after its key:
//! `viewer-<key>.approved`, and `viewer-<key>.removed` once it was taken off. A removal is never undone by an approval, so
//! an old signed approval cannot bring a browser back. The server can deliver approvals and removals; only a browser
//! already on this list can sign an approval.
//!
//! `viewer-<key>.person` is the browser of somebody the owner allows (ADR 0097). It can approve nobody and no approval
//! turns it into one of the owner's. Nothing lets it in yet: that waits for the security review.
use crate::{signin_files, HostError};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use beacon_remote_core::peer_identity::{self, ViewerApproval};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// Bounds the message to the worker and what a hostile server could make this computer store.
pub(crate) const MAX_APPROVED: usize = 32;
const MAX_REMOVED: usize = 1024;

type Key = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Approved,
    Person,
    Removed,
}

pub(crate) fn key(text: &str) -> Option<Key> {
    let raw: Key = URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()?;
    // One spelling for each key, so a name or a removal always means the same browser.
    (URL_SAFE_NO_PAD.encode(raw) == text).then_some(raw)
}

fn file_name(key: &Key, mark: Mark) -> String {
    use std::fmt::Write;
    let mut name = String::from("viewer-");
    for byte in key {
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(match mark {
        Mark::Approved => ".approved",
        Mark::Person => ".person",
        Mark::Removed => ".removed",
    });
    name
}

fn parse_name(name: &str) -> Option<(Key, Mark)> {
    let rest = name.strip_prefix("viewer-")?;
    let (hex, mark) = if let Some(hex) = rest.strip_suffix(".approved") {
        (hex, Mark::Approved)
    } else if let Some(hex) = rest.strip_suffix(".person") {
        (hex, Mark::Person)
    } else {
        (rest.strip_suffix(".removed")?, Mark::Removed)
    };
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    let mut key = [0; 32];
    for (at, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).ok()?;
    }
    Some((key, mark))
}

/// Whether a file in the private folder is one of these, for uninstall.
pub(crate) fn is_state_name(name: &str) -> bool {
    parse_name(name).is_some()
}

/// One signed approval as the server delivers it.
pub(crate) struct Delivered {
    pub approval: ViewerApproval,
    /// The browser that signed it, URL-safe base64.
    pub approver: String,
    pub signature: String,
}

pub(crate) struct Viewers {
    folder: PathBuf,
    acl: String,
    endpoint: String,
    approved: BTreeSet<Key>,
    people: BTreeSet<Key>,
    removed: BTreeSet<Key>,
}

impl Viewers {
    /// `endpoint` is this service's own public key, URL-safe base64.
    pub(crate) fn open(folder: &Path, endpoint: &str) -> Result<Self, HostError> {
        Self::open_with_acl(folder, endpoint, signin_files::PRIVATE_FILE)
    }
    fn open_with_acl(folder: &Path, endpoint: &str, acl: &str) -> Result<Self, HostError> {
        let mut viewers = Self {
            folder: folder.to_owned(),
            acl: acl.to_owned(),
            endpoint: endpoint.to_owned(),
            approved: BTreeSet::new(),
            people: BTreeSet::new(),
            removed: BTreeSet::new(),
        };
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let Some((key, mark)) = entry.file_name().to_str().and_then(parse_name) else {
                continue;
            };
            match mark {
                // A removal counts even if its file was tampered with; an approval only from a file nobody else could
                // have written.
                Mark::Removed => {
                    viewers.removed.insert(key);
                }
                Mark::Approved => {
                    signin_files::read(&entry.path(), acl, 0)?;
                    viewers.approved.insert(key);
                }
                // Only ever lowers what a key may do, so it counts whoever wrote it.
                Mark::Person => {
                    viewers.people.insert(key);
                }
            }
        }
        Ok(viewers)
    }

    /// Reads the folder again, for a browser approved here meanwhile. What was removed stays removed.
    pub(crate) fn reload(&mut self) -> Result<(), HostError> {
        let mut fresh = Self::open_with_acl(&self.folder, &self.endpoint, &self.acl)?;
        fresh.removed.append(&mut self.removed);
        *self = fresh;
        Ok(())
    }

    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn is_owners(&self, key: &Key) -> bool {
        self.approved.contains(key) && !self.people.contains(key) && !self.removed.contains(key)
    }

    /// The keys the worker may accept, URL-safe base64. A person's is not among them (ADR 0097).
    pub(crate) fn approved(&self) -> Vec<String> {
        self.approved
            .iter()
            .filter(|key| self.is_owners(key))
            .map(|key| URL_SAFE_NO_PAD.encode(key))
            .collect()
    }

    /// Adds a browser on this computer's own authority: elevated setup or local approval, never the server.
    pub(crate) fn add_local(&mut self, key: Key) -> Result<(), HostError> {
        if self.removed.contains(&key) {
            return Err("This browser was removed here; it needs a new key to be approved".into());
        }
        if self.people.contains(&key) {
            return Err(
                "This browser belongs to somebody else you allowed; remove it first".into(),
            );
        }
        if self.approved.contains(&key) {
            return Ok(());
        }
        if self.approved().len() >= MAX_APPROVED {
            return Err("Too many approved browsers; remove one first".into());
        }
        signin_files::create(
            &self.folder.join(file_name(&key, Mark::Approved)),
            &[],
            &self.acl,
        )?;
        self.approved.insert(key);
        Ok(())
    }

    /// The browsers of people the owner allows, URL-safe base64.
    pub(crate) fn people(&self) -> Vec<String> {
        self.people
            .difference(&self.removed)
            .map(|key| URL_SAFE_NO_PAD.encode(key))
            .collect()
    }

    /// Whom a connection may be made with. The server says whether it is the owner's (`None`) or a person's, with that
    /// person's browser; this list decides. The two never mix, so a wrong word from the server lets in nobody new.
    pub(crate) fn for_connection(&self, person: Option<&str>) -> Result<Vec<String>, HostError> {
        let Some(person) = person else {
            return Ok(self.approved());
        };
        if !self.people().iter().any(|key| key == person) {
            return Err("This person's browser is not approved on this computer".into());
        }
        Ok(vec![person.to_owned()])
    }

    /// Adds a person's browser on this computer's own authority. One of the owner's stays the owner's.
    pub(crate) fn add_person(&mut self, key: Key) -> Result<(), HostError> {
        if self.removed.contains(&key) || self.approved.contains(&key) {
            return Err("This browser was used here before; it needs a new key".into());
        }
        if self.people.contains(&key) {
            return Ok(());
        }
        if self.people().len() >= MAX_APPROVED {
            return Err("Too many approved browsers; remove one first".into());
        }
        signin_files::create(
            &self.folder.join(file_name(&key, Mark::Person)),
            &[],
            &self.acl,
        )?;
        self.people.insert(key);
        Ok(())
    }

    /// Takes a person's browser off. Only somebody at this computer can put it back, so nothing has to remember it.
    pub(crate) fn drop_person(&mut self, key: Key) -> Result<(), HostError> {
        if !self.people.contains(&key) {
            return Ok(());
        }
        // Without its mark a key that also counts as approved would become one of the owner's.
        if self.approved.contains(&key) {
            return self.remove(key);
        }
        fs::remove_file(self.folder.join(file_name(&key, Mark::Person)))?;
        self.people.remove(&key);
        Ok(())
    }

    /// Adds a browser that an approved one vouched for. Anything else is refused.
    pub(crate) fn accept(&mut self, delivered: &Delivered, now_ms: u64) -> Result<(), HostError> {
        let refused = || HostError::from("Browser approval refused");
        let approver = key(&delivered.approver).ok_or_else(refused)?;
        let viewer = key(&delivered.approval.viewer_key).ok_or_else(refused)?;
        if delivered.approval.endpoint_key != self.endpoint || !self.is_owners(&approver) {
            return Err(refused());
        }
        peer_identity::verify_approval(
            &approver,
            &delivered.approval,
            &delivered.signature,
            now_ms,
        )
        .map_err(|_| refused())?;
        self.add_local(viewer)
    }

    /// Takes a browser off for good. Only lowers access, so the server may ask for it.
    pub(crate) fn remove(&mut self, key: Key) -> Result<(), HostError> {
        // Refused in memory first: a full disk must not keep a removed browser allowed while the service runs.
        if !self.removed.insert(key) {
            return Ok(());
        }
        if self.removed.len() > MAX_REMOVED && !self.approved.contains(&key) {
            // A key this computer never approved needs no lasting marker; dropping it grants nothing.
            self.removed.remove(&key);
            return Ok(());
        }
        signin_files::create(
            &self.folder.join(file_name(&key, Mark::Removed)),
            &[],
            &self.acl,
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const COMPUTER: &str = "_Rckbyv1FXudm4XVVu4GF44HeZktSPqaLLuiZtpMBYQ";
    const ANOTHER: &str = "6kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iw";
    const NOW: u64 = 1_798_300_000_000;

    fn text(key: &SigningKey) -> String {
        peer_identity::public_key_text(key)
    }
    fn raw(key: &SigningKey) -> Key {
        key.verifying_key().to_bytes()
    }
    fn approve(by: &SigningKey, whom: &SigningKey, endpoint: &str) -> Delivered {
        let approval = ViewerApproval {
            endpoint_key: endpoint.into(),
            viewer_key: text(whom),
            issued_at_ms: NOW,
        };
        Delivered {
            signature: URL_SAFE_NO_PAD.encode(by.sign(&approval.bytes().unwrap()).to_bytes()),
            approver: text(by),
            approval,
        }
    }
    pub(crate) struct Folder(PathBuf);
    impl Folder {
        pub(crate) fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("beacon-viewers-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        pub(crate) fn open(&self) -> Viewers {
            let sid = crate::availability::current_sid().unwrap();
            let acl = format!("O:{sid}G:{sid}D:P(A;;FA;;;{sid})");
            Viewers::open_with_acl(&self.0, COMPUTER, &acl).unwrap()
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_an_approved_browser_can_add_another_and_only_here() {
        let folder = Folder::new();
        let [first, second, stranger] = [1, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mut viewers = folder.open();
        // With an empty list, nobody can add anyone, themselves included.
        for by in [&first, &stranger] {
            assert!(viewers.accept(&approve(by, by, COMPUTER), NOW).is_err());
        }
        assert!(viewers.approved().is_empty());
        viewers.add_local(raw(&first)).unwrap();
        // Signed by someone not on the list, for another computer, or claiming the approver's name.
        assert!(viewers
            .accept(&approve(&stranger, &second, COMPUTER), NOW)
            .is_err());
        assert!(viewers
            .accept(&approve(&first, &second, ANOTHER), NOW)
            .is_err());
        let mut forged = approve(&stranger, &second, COMPUTER);
        forged.approver = text(&first);
        assert!(viewers.accept(&forged, NOW).is_err());
        assert_eq!(viewers.approved(), [text(&first)]);
        viewers
            .accept(&approve(&first, &second, COMPUTER), NOW)
            .unwrap();
        // It survives a restart of the service.
        let mut expected = vec![text(&first), text(&second)];
        let mut kept = folder.open().approved();
        expected.sort();
        kept.sort();
        assert_eq!(kept, expected);
    }

    #[test]
    fn a_removed_browser_stays_removed_and_can_add_nobody() {
        let folder = Folder::new();
        let [first, second, third] = [1, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mut viewers = folder.open();
        viewers.add_local(raw(&first)).unwrap();
        let old = approve(&first, &second, COMPUTER);
        viewers.accept(&old, NOW).unwrap();
        viewers.remove(raw(&second)).unwrap();
        for mut viewers in [viewers, folder.open()] {
            assert_eq!(viewers.approved(), [text(&first)]);
            assert!(viewers.accept(&old, NOW).is_err());
            assert!(viewers.add_local(raw(&second)).is_err());
            assert!(viewers
                .accept(&approve(&second, &third, COMPUTER), NOW)
                .is_err());
        }
    }

    #[test]
    fn a_persons_browser_adds_nobody_and_never_becomes_the_owners() {
        let folder = Folder::new();
        let [owner, person, friend] = [1, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mark = |key: &SigningKey| folder.0.join(file_name(&raw(key), Mark::Person));
        folder.open().add_local(raw(&owner)).unwrap();
        folder.open().add_person(raw(&person)).unwrap();
        assert_eq!(folder.open().people(), [text(&person)]);
        assert!(folder.open().add_person(raw(&owner)).is_err());
        for _ in 0..2 {
            let mut viewers = folder.open();
            assert_eq!(viewers.approved(), [text(&owner)], "not let in yet");
            assert!(viewers
                .accept(&approve(&person, &friend, COMPUTER), NOW)
                .is_err());
            // Neither the person themself, nor the owner's browser, nor this computer lifts the mark.
            assert!(viewers
                .accept(&approve(&person, &person, COMPUTER), NOW)
                .is_err());
            assert!(viewers
                .accept(&approve(&owner, &person, COMPUTER), NOW)
                .is_err());
            assert!(viewers.add_local(raw(&person)).is_err());
        }
        // A key with both marks counts as the person's.
        folder.open().add_local(raw(&friend)).unwrap();
        fs::write(mark(&friend), b"").unwrap();
        let mut viewers = folder.open();
        assert_eq!(viewers.approved(), [text(&owner)]);
        let other = SigningKey::from_bytes(&[4; 32]);
        assert!(viewers
            .accept(&approve(&friend, &other, COMPUTER), NOW)
            .is_err());
        // Taken away: nobody, until somebody here approves it again. One with both marks is out for good.
        viewers.drop_person(raw(&person)).unwrap();
        viewers.drop_person(raw(&friend)).unwrap();
        viewers.drop_person(raw(&owner)).unwrap();
        for viewers in [&viewers, &folder.open()] {
            assert!(viewers.people().is_empty());
            assert_eq!(viewers.approved(), [text(&owner)]);
        }
        folder.open().add_person(raw(&person)).unwrap();
        assert!(folder.open().add_person(raw(&friend)).is_err());
        assert!(is_state_name(&file_name(&raw(&person), Mark::Person)));
    }

    #[test]
    fn a_connection_is_the_owners_or_one_persons_and_never_both() {
        let folder = Folder::new();
        let [owner, person, other] = [1, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mut viewers = folder.open();
        viewers.add_local(raw(&owner)).unwrap();
        viewers.add_person(raw(&person)).unwrap();
        assert_eq!(viewers.for_connection(None).unwrap(), [text(&owner)]);
        assert_eq!(
            viewers.for_connection(Some(&text(&person))).unwrap(),
            [text(&person)]
        );
        // The server cannot pass the owner's browser, one nobody approved here, or nonsense off as a person's.
        for wrong in [text(&owner), text(&other), String::new(), "*".into()] {
            assert!(viewers.for_connection(Some(&wrong)).is_err());
        }
        viewers.drop_person(raw(&person)).unwrap();
        assert!(viewers.for_connection(Some(&text(&person))).is_err());
    }

    #[test]
    fn what_the_server_says_takes_a_person_off_and_puts_nobody_on() {
        let folder = Folder::new();
        let [owner, person, other] = [1, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mut viewers = folder.open();
        viewers.add_local(raw(&owner)).unwrap();
        viewers.add_person(raw(&person)).unwrap();
        let mut say = |body: serde_json::Value| {
            let result =
                crate::signin_lease::apply_viewers(body.to_string().as_bytes(), &mut viewers, NOW);
            (result.is_ok(), viewers.approved(), viewers.people())
        };
        let both = (vec![text(&owner)], vec![text(&person)]);
        let said = say(serde_json::json!({"approvals":[],"removed":[],"peopleRemoved":[]}));
        assert_eq!(said, (true, both.0.clone(), both.1.clone()));
        // There is no way to say that somebody is allowed.
        let said = say(
            serde_json::json!({"approvals":[],"removed":[],"peopleRemoved":[],"people":[text(&other)]}),
        );
        assert_eq!(said, (false, both.0.clone(), both.1));
        let said = say(
            serde_json::json!({"approvals":[],"removed":[],"peopleRemoved":[text(&person),text(&other),text(&owner)]}),
        );
        assert_eq!(said, (true, both.0, Vec::new()));
    }

    #[test]
    fn a_browser_approved_here_is_seen_without_a_restart() {
        let folder = Folder::new();
        let [first, second] = [1, 2].map(|seed| SigningKey::from_bytes(&[seed; 32]));
        let mut service = folder.open();
        folder.open().add_local(raw(&first)).unwrap();
        folder.open().add_local(raw(&second)).unwrap();
        assert!(service.approved().is_empty());
        service.remove(raw(&second)).unwrap();
        service.reload().unwrap();
        assert_eq!(service.approved(), [text(&first)]);
    }

    #[test]
    fn the_list_is_bounded_and_ignores_other_files() {
        let folder = Folder::new();
        fs::write(folder.0.join("viewer-zz.approved"), b"").unwrap();
        fs::write(folder.0.join("supervisor.log"), b"").unwrap();
        let mut viewers = folder.open();
        assert!(viewers.approved().is_empty());
        for seed in 0..MAX_APPROVED as u8 {
            viewers.add_local([seed; 32]).unwrap();
        }
        assert!(viewers.add_local([200; 32]).is_err());
        viewers.remove([0; 32]).unwrap();
        viewers.add_local([200; 32]).unwrap();
        assert!(is_state_name(&file_name(&[7; 32], Mark::Removed)));
        assert!(!is_state_name("viewer-07.approved"));
        assert!(!is_state_name("identity.dpapi"));
    }
}
