//! Fixed per-user targets shared by setup and the final read-only absence check.
use crate::OWNED;
use std::path::{Path, PathBuf};
/// What the programs keep in `BeaconRemote` of the person's local data folder, besides `REMOVAL_ORDERED`: the pairing, the
/// access choices, the settings and downloaded updates. Anything else there is not ours and stays.
pub(crate) const SAVED: &[&str] = &[
    "identity.dpapi",
    "identity.tmp",
    "access.dpapi",
    "access.tmp",
    "browsers.dpapi",
    "browsers.tmp",
    "presence.lock",
    "removal.server",
    "clipboard-mode.txt",
    "clipboard-last-write.txt",
    "tray-told.txt",
    "drive-folder.txt",
    "print-printers.txt",
    "updates",
];

pub(crate) const LOGS: [&str; 5] = [
    "feature-relay.log",
    "errors.log",
    "errors.old.log",
    "errors.new",
    "errors.sending",
];
pub(crate) const EXTRA: [&str; 3] = ["installed.json", "Uninstall.ps1", "update.log"];
pub(crate) fn staged_commit(name: &str) -> bool {
    (8..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn final_paths(install: &Path, credentials: &Path, shortcut: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = OWNED
        .into_iter()
        .chain(EXTRA)
        .map(|name| install.join(name))
        .collect();
    paths.extend(
        SAVED
            .iter()
            .copied()
            .chain(["removal.ordered"])
            .map(|name| credentials.join(name)),
    );
    if let Some(root) = credentials.parent() {
        paths.extend(LOGS.map(|name| root.join("Beacon Remote").join(name)));
    }
    paths.push(shortcut.to_owned());
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_is_profile_scoped_and_includes_reinstallation_sentinels() {
        let install = Path::new("profile/Programs/Beacon Remote");
        let saved = Path::new("profile/BeaconRemote");
        let paths = final_paths(install, saved, Path::new("profile/Menu/Beacon Remote.lnk"));
        for target in [
            install.join("update.log"),
            install.join("Uninstall Beacon Remote.exe"),
            saved.join("identity.dpapi"),
            saved.join("removal.ordered"),
            saved.join("updates"),
            PathBuf::from("profile/Beacon Remote/errors.sending"),
        ] {
            assert!(paths.contains(&target));
        }
        assert!(paths.iter().all(|path| path.starts_with("profile")));
        assert!(!paths.contains(&install.join("notes.txt")));
        assert!(!paths.contains(&PathBuf::from("profile/Downloads/Beacon Remote/photo.jpg")));
    }
    #[test]
    fn staging_is_one_hex_commit_component() {
        assert!(staged_commit("abcdef12"));
        for name in [
            "",
            "dead",
            "../abcdef12",
            "abcdeXYZ",
            "0123456789abcdef0123456789abcdef01234567890",
        ] {
            assert!(!staged_commit(name));
        }
    }
}
