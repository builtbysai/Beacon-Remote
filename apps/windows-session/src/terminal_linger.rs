//! A terminal that finishes its work after its connection ends (ADR 0080, item 9): how long it may run alone, what of its
//! output is kept for a reconnect, and when it must end. Platform-free, so it is tested everywhere; the Windows terminal
//! drives it.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a terminal runs alone unless the person chose, and the most it may.
pub const DEFAULT_MINUTES: u64 = 30;
pub const MAX_MINUTES: u64 = 120;
/// Output kept on the computer for a reconnect: the last this many bytes.
pub const KEPT_BYTES: usize = 256 * 1024;
/// How often the computer asks the server whether the terminal may go on.
pub const ASK_EVERY: Duration = Duration::from_secs(15);

/// The time limit the viewer asked for, in minutes: none means the default, anything else is kept within 1 to 120.
pub fn limit(asked: Option<u64>) -> Duration {
    let minutes = asked.unwrap_or(DEFAULT_MINUTES).clamp(1, MAX_MINUTES);
    Duration::from_secs(minutes * 60)
}

/// How a terminal that ran alone ended, as the server and the owner hear it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The shell ended by itself, with this exit code.
    Finished(u32),
    Limit,
    /// The owner's Stop, on the computer or from the web.
    Stopped,
    /// "Go offline" on the computer.
    Offline,
    /// The server said it may not go on.
    Refused,
    Failed,
}
impl Ending {
    pub fn wire(self) -> &'static str {
        match self {
            Ending::Finished(_) => "finished",
            Ending::Limit => "limit",
            Ending::Stopped => "stopped",
            Ending::Offline => "offline",
            Ending::Refused => "refused",
            Ending::Failed => "failed",
        }
    }
    pub fn code(self) -> Option<u32> {
        match self {
            Ending::Finished(code) => Some(code),
            _ => None,
        }
    }
    /// In words, for the computer's own window.
    pub fn words(self) -> String {
        match self {
            Ending::Finished(code) => format!("finished (exit code {code})"),
            Ending::Limit => "ended at its time limit".into(),
            Ending::Stopped => "stopped".into(),
            Ending::Offline => "ended: the computer went offline".into(),
            Ending::Refused => "ended: it was no longer allowed".into(),
            Ending::Failed => "ended".into(),
        }
    }
}

/// The last [`KEPT_BYTES`] of output. Once something has been dropped, what is kept starts after a line break, so a
/// reconnect does not begin in the middle of a line.
#[derive(Default)]
pub struct Kept {
    bytes: VecDeque<u8>,
    cut: bool,
}
impl Kept {
    pub fn push(&mut self, more: &[u8]) {
        self.bytes.extend(more);
        if self.bytes.len() > KEPT_BYTES {
            let over = self.bytes.len() - KEPT_BYTES;
            self.bytes.drain(..over);
            self.cut = true;
        }
    }
    /// Everything kept, once.
    pub fn take(&mut self) -> Vec<u8> {
        let mut all: Vec<u8> = self.bytes.drain(..).collect();
        if std::mem::take(&mut self.cut) {
            match all.iter().position(|&byte| byte == b'\n') {
                Some(at) => {
                    all.drain(..=at);
                }
                None => all.clear(),
            }
        }
        all
    }
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// What a terminal running alone checks, over and over, to know whether it must end.
pub struct Alone {
    pub until: Instant,
    asked: Option<Instant>,
}
/// What is known right now.
#[derive(Default, Clone, Copy)]
pub struct Now {
    /// The shell's exit code, once it has ended.
    pub exited: Option<u32>,
    pub stop: bool,
    pub offline: bool,
    /// The server's last answer, if one came since the last check. No answer (away) changes nothing.
    pub allowed: Option<bool>,
}
impl Alone {
    pub fn new(now: Instant, limit: Duration) -> Self {
        Self {
            until: now + limit,
            asked: None,
        }
    }
    /// Whether it is time to ask the server again; asking counts from here.
    pub fn ask(&mut self, now: Instant) -> bool {
        if self.asked.is_some_and(|at| now < at + ASK_EVERY) {
            return false;
        }
        self.asked = Some(now);
        true
    }
    /// How it must end now, if it must. What the person did comes first, then the shell's own end, then the rest.
    pub fn ending(&self, now: Instant, known: Now) -> Option<Ending> {
        if known.stop {
            Some(Ending::Stopped)
        } else if known.offline {
            Some(Ending::Offline)
        } else if let Some(code) = known.exited {
            Some(Ending::Finished(code))
        } else if known.allowed == Some(false) {
            Some(Ending::Refused)
        } else if now >= self.until {
            Some(Ending::Limit)
        } else {
            None
        }
    }
    pub fn left(&self, now: Instant) -> Duration {
        self.until.saturating_duration_since(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_is_thirty_minutes_unless_chosen_and_two_hours_at_most() {
        assert_eq!(limit(None), Duration::from_secs(30 * 60));
        assert_eq!(limit(Some(5)), Duration::from_secs(5 * 60));
        assert_eq!(limit(Some(0)), Duration::from_secs(60));
        assert_eq!(limit(Some(10_000)), Duration::from_secs(120 * 60));
    }

    #[test]
    fn kept_output_is_the_last_part_and_starts_on_a_new_line() {
        let mut kept = Kept::default();
        kept.push(b"hello\r\n");
        assert_eq!(kept.take(), b"hello\r\n");
        assert!(kept.is_empty());
        let mut line = vec![b'x'; 1000];
        line.extend(b"\r\n");
        for _ in 0..400 {
            kept.push(&line);
        }
        assert_eq!(kept.len(), KEPT_BYTES);
        let all = kept.take();
        assert!(all.len() <= KEPT_BYTES);
        assert!(all.starts_with(b"xxx") && all.ends_with(b"\r\n"));
        assert_eq!(all.len() % line.len(), 0, "starts at a line");
        // One long line with no break at all keeps nothing rather than half a line.
        kept.push(&vec![b'y'; KEPT_BYTES + 10]);
        assert!(kept.take().is_empty());
    }

    #[test]
    fn it_ends_for_the_right_reason_in_the_right_order() {
        let start = Instant::now();
        let alone = Alone::new(start, limit(Some(1)));
        let soon = start + Duration::from_secs(10);
        assert_eq!(alone.ending(soon, Now::default()), None);
        // The server being away changes nothing; a no ends it.
        assert_eq!(
            alone.ending(
                soon,
                Now {
                    allowed: Some(true),
                    ..Now::default()
                }
            ),
            None
        );
        assert_eq!(
            alone.ending(
                soon,
                Now {
                    allowed: Some(false),
                    ..Now::default()
                }
            ),
            Some(Ending::Refused)
        );
        assert_eq!(
            alone.ending(
                soon,
                Now {
                    exited: Some(2),
                    ..Now::default()
                }
            ),
            Some(Ending::Finished(2))
        );
        // A person's Stop and Go offline win over everything else.
        let all = Now {
            exited: Some(0),
            stop: true,
            offline: true,
            allowed: Some(false),
        };
        assert_eq!(alone.ending(soon, all), Some(Ending::Stopped));
        assert_eq!(
            alone.ending(soon, Now { stop: false, ..all }),
            Some(Ending::Offline)
        );
        let late = start + Duration::from_secs(61);
        assert_eq!(alone.ending(late, Now::default()), Some(Ending::Limit));
        assert_eq!(alone.left(late), Duration::ZERO);
        assert_eq!(Ending::Finished(4).wire(), "finished");
        assert_eq!(Ending::Finished(4).code(), Some(4));
        assert_eq!(Ending::Limit.code(), None);
    }

    #[test]
    fn the_server_is_asked_every_fifteen_seconds() {
        let start = Instant::now();
        let mut alone = Alone::new(start, limit(None));
        assert!(alone.ask(start));
        assert!(!alone.ask(start + Duration::from_secs(14)));
        assert!(alone.ask(start + Duration::from_secs(15)));
        assert!(!alone.ask(start + Duration::from_secs(16)));
    }
}
