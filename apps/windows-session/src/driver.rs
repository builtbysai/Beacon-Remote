//! Whether this session's keyboard and mouse count (ADR 0076). Several people may be connected to one computer, each
//! with a helper process of their own, and one of them drives. The server says who; input from the others is refused
//! here, whatever their page sends. Until the server has spoken nobody drives.
use std::sync::atomic::{AtomicBool, Ordering};

static DRIVING: AtomicBool = AtomicBool::new(false);

pub fn is_driving() -> bool {
    DRIVING.load(Ordering::Acquire)
}
/// For a process that serves the owner's own connection, whose input is judged elsewhere.
pub fn assume() {
    DRIVING.store(true, Ordering::Release);
}
/// Takes the server's word from a signaling message; any other message changes nothing. True when it was only that.
pub fn hear(body: &serde_json::Value) -> bool {
    let word = body["driving"].as_bool();
    match body["type"].as_str() {
        Some("joined") => {
            DRIVING.store(word == Some(true), Ordering::Release);
            false
        }
        Some("driver") => {
            DRIVING.store(word == Some(true), Ordering::Release);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_servers_clear_word_lets_a_session_drive() {
        assert!(!hear(&json!({"type":"joined","driving":true})));
        assert!(is_driving());
        assert!(!hear(&json!({"type":"answer","driving":false})));
        assert!(is_driving());
        assert!(hear(&json!({"type":"driver","driving":false})));
        assert!(!is_driving());
        // Anything but a plain true is a no.
        assert!(hear(&json!({"type":"driver","driving":"true"})));
        assert!(!is_driving());
        assert!(!hear(&json!({"type":"joined"})));
        assert!(!is_driving());
    }
}
