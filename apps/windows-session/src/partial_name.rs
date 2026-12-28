//! Reserve a distinct name for in-progress transfers. A suffix alone is not ownership.
pub(crate) fn is_partial(name: &str) -> bool {
    name.strip_prefix("BeaconRemote-part-")
        .and_then(|s| s.strip_suffix(".beaconpart"))
        .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_and_legacy_names_are_preserved() {
        assert!(is_partial(&format!(
            "BeaconRemote-part-{}.beaconpart",
            "a".repeat(64)
        )));
        for name in [
            "mine.beaconpart",
            "whole.jpg",
            "BeaconRemote-part-deadbeef.beaconpart",
            "BeaconRemote-part-../file.beaconpart",
        ] {
            assert!(!is_partial(name));
        }
    }
}
