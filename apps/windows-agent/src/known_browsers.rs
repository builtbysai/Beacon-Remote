//! ADR 0112: the browsers somebody at this computer let in by hand. "Without asking" counts only for one of these, and
//! only when it proves itself; the server names who asks, but its word alone opens nothing.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

const MOST: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Known {
    key: String,
    /// The account this computer belongs to, or a person it is shared with. Neither stands in for the other.
    own: bool,
    /// The person at the computer allowed control, not only viewing.
    control: bool,
}

/// One writer at a time: every session reports on a thread of its own.
static FILE: Mutex<()> = Mutex::new(());
fn alone() -> MutexGuard<'static, ()> {
    FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
fn path() -> io::Result<PathBuf> {
    Ok(crate::state_path()?.with_file_name("browsers.dpapi"))
}
/// Unreadable or missing: nobody is known, and everybody is asked about.
fn load() -> Vec<Known> {
    path()
        .and_then(fs::read)
        .and_then(|bytes| crate::credentials::unprotect(&bytes))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
fn save(list: &[Known]) -> io::Result<()> {
    let path = path()?;
    let temporary = path.with_extension("tmp");
    fs::write(
        &temporary,
        crate::credentials::protect(&serde_json::to_vec(list)?)?,
    )?;
    fs::rename(temporary, path)
}
/// A browser's public key as the website writes it, and nothing else.
/// A browser key in its one spelling, and a point that can carry a signature: a weak key would let anybody sign as it.
pub(crate) fn valid(key: &str) -> bool {
    key.len() == 43
        && URL_SAFE_NO_PAD
            .decode(key)
            .ok()
            .and_then(|raw| <[u8; 32]>::try_from(raw).ok())
            .is_some_and(|raw| {
                URL_SAFE_NO_PAD.encode(raw) == key
                    && ed25519_dalek::VerifyingKey::from_bytes(&raw)
                        .is_ok_and(|point| !point.is_weak())
            })
}
fn covers(list: &[Known], key: &str, own: bool, control: bool) -> bool {
    list.iter()
        .any(|known| known.key == key && known.own == own && (known.control || !control))
}
fn with(mut list: Vec<Known>, key: &str, own: bool, control: bool) -> Vec<Known> {
    let had = list
        .iter()
        .any(|known| known.key == key && known.own == own && known.control);
    list.retain(|known| known.key != key || known.own != own);
    list.push(Known {
        key: key.to_owned(),
        own,
        control: control || had,
    });
    let extra = list.len().saturating_sub(MOST);
    list.drain(..extra);
    list
}

pub(crate) fn knows(key: &str, own: bool, control: bool) -> bool {
    valid(key) && covers(&load(), key, own, control)
}
/// After somebody here pressed Allow and the browser proved its key.
pub(crate) fn remember(key: &str, own: bool, control: bool) {
    if !valid(key) {
        return;
    }
    let _alone = alone();
    let list = load();
    if !covers(&list, key, own, control) {
        let _ = save(&with(list, key, own, control));
    }
}
/// "Without asking" was turned off: turned on again, everybody is asked about once more.
pub(crate) fn forget(own: bool) -> io::Result<()> {
    let _alone = alone();
    let mut list = load();
    let before = list.len();
    list.retain(|known| known.own != own);
    if list.len() == before {
        return Ok(());
    }
    save(&list)
}

/// A computer that is added anew, maybe to another account, starts with nobody known.
pub(crate) fn forget_everyone() -> io::Result<()> {
    let _alone = alone();
    match fs::remove_file(path()?) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(number: u8) -> String {
        URL_SAFE_NO_PAD.encode([number; 32])
    }
    #[test]
    fn a_browser_counts_only_for_what_was_allowed_here() {
        assert!(!covers(&[], &key(1), true, false));
        let list = with(Vec::new(), &key(1), false, false);
        assert!(covers(&list, &key(1), false, false));
        assert!(
            !covers(&list, &key(1), false, true),
            "viewing is not control"
        );
        assert!(
            !covers(&list, &key(1), true, false),
            "a person is not the owner"
        );
        assert!(!covers(&list, &key(2), false, false));
        let list = with(list, &key(1), false, true);
        assert_eq!(list.len(), 1);
        assert!(covers(&list, &key(1), false, true));
        // Allowed to view later on, it keeps what it had.
        assert!(covers(
            &with(list, &key(1), false, false),
            &key(1),
            false,
            true
        ));
    }
    #[test]
    fn the_oldest_goes_when_there_are_too_many() {
        let list = (0..=MOST as u8).fold(Vec::new(), |list, number| {
            with(list, &key(number), true, true)
        });
        assert_eq!(list.len(), MOST);
        assert!(!covers(&list, &key(0), true, true));
        assert!(covers(&list, &key(MOST as u8), true, true));
    }
    #[test]
    fn only_a_real_key_is_a_key() {
        let real = ed25519_dalek::SigningKey::from_bytes(&[3; 32]).verifying_key();
        let text = URL_SAFE_NO_PAD.encode(real.to_bytes());
        assert!(valid(&text));
        // The identity point is weak, and the same key spelt with different unused bits is not this key.
        let mut weak = [0u8; 32];
        weak[0] = 1;
        let mut other_spelling = text.clone();
        let last = other_spelling.pop().unwrap();
        let index = URL_SAFE_NO_PAD_ALPHABET.find(last).unwrap();
        other_spelling.push(URL_SAFE_NO_PAD_ALPHABET.as_bytes()[index ^ 1] as char);
        for wrong in [
            "",
            "abc",
            &"A".repeat(44),
            &"=".repeat(43),
            &"/".repeat(43),
            &URL_SAFE_NO_PAD.encode(weak),
            &other_spelling,
        ] {
            assert!(!valid(wrong), "{wrong}");
        }
    }
    const URL_SAFE_NO_PAD_ALPHABET: &str =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
}
