//! ADR 0079: how much of the relay the picture of a relayed connection may use. The server divides the relay between the
//! connections that use it; within that share, the rate gives way when packets get lost or late.
use std::time::{Duration, Instant};

/// Below this the picture is not usable, so nothing pushes it lower.
pub(crate) const FLOOR: u32 = 1_000_000;
const CEILING: u32 = 16_000_000;
/// After a change, the next reports still describe the old rate.
const HOLD: Duration = Duration::from_secs(3);
/// This long without trouble before trying more.
const GOOD: Duration = Duration::from_secs(6);
/// Packets waiting this much longer than on the quietest moment means the path is full.
const LATE: f64 = 0.15;

pub(crate) struct RelayRate {
    share: u32,
    rate: u32,
    changed: Instant,
    good_since: Option<Instant>,
    quickest: f64,
}
impl RelayRate {
    pub(crate) fn new(share: u32, now: Instant) -> Self {
        let share = share.clamp(FLOOR, CEILING);
        Self {
            share,
            rate: share,
            changed: now,
            good_since: None,
            quickest: f64::INFINITY,
        }
    }
    pub(crate) fn rate(&self) -> u32 {
        self.rate
    }
    /// The server's new division: less takes effect at once; more is reached step by step if the path had trouble.
    pub(crate) fn share(&mut self, share: u32) {
        let share = share.clamp(FLOOR, CEILING);
        self.rate = if self.rate == self.share {
            share
        } else {
            self.rate.min(share)
        };
        self.share = share;
    }
    /// A report from the viewer: the part of the packets that got lost, and the round trip in seconds.
    pub(crate) fn observe(&mut self, loss: f64, trip: f64, now: Instant) {
        if trip > 0.0 {
            self.quickest = self.quickest.min(trip);
        }
        let bad = loss > 0.04 || trip > self.quickest + LATE;
        if bad {
            self.good_since = None;
        } else {
            self.good_since.get_or_insert(now);
        }
        if now.duration_since(self.changed) < HOLD {
            return;
        }
        let next = if bad {
            (self.rate / 10 * 7).max(FLOOR)
        } else if self
            .good_since
            .is_some_and(|since| now.duration_since(since) >= GOOD)
        {
            (self.rate / 10 * 12).min(self.share)
        } else {
            return;
        };
        if next != self.rate {
            self.rate = next;
            self.changed = now;
            self.good_since = None;
        }
    }
}
/// Holds the picture to its rate whatever is on screen: even at its lowest quality an encoder can need several times the
/// rate it was given (measured: 10 Mbit/s of random noise when asked for 1). The next picture then waits its turn.
#[derive(Default)]
pub(crate) struct Budget {
    /// When everything sent so far would have been through at exactly the rate.
    paid: Option<Instant>,
}
impl Budget {
    /// A quiet moment saves up this much, so that a keyframe or a new window goes out at once.
    const SAVED: Duration = Duration::from_millis(500);
    pub(crate) fn sent(&mut self, bytes: usize, rate: u32, now: Instant) {
        let cost = Duration::from_secs_f64(bytes as f64 * 8.0 / f64::from(rate.max(1)));
        // A clock that has just started has nothing before it to save from.
        let start = now.checked_sub(Self::SAVED).unwrap_or(now);
        self.paid = Some(self.paid.map_or(start, |paid| paid.max(start)) + cost);
    }
    pub(crate) fn spent(&self, now: Instant) -> bool {
        self.paid.is_some_and(|paid| paid > now)
    }
}
/// The address and port of a relayed candidate, from its line.
pub(crate) fn relay_address(candidate: &str) -> Option<(String, u16)> {
    let parts = candidate.split_whitespace().collect::<Vec<_>>();
    let kind = parts.iter().position(|part| *part == "typ")? + 1;
    (parts.get(kind) == Some(&"relay"))
        .then(|| Some(((*parts.get(4)?).to_owned(), parts.get(5)?.parse().ok()?)))?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }
    #[test]
    fn follows_the_share_while_the_path_is_good() {
        let start = Instant::now();
        let mut rate = RelayRate::new(16_000_000, start);
        rate.share(8_000_000);
        assert_eq!(rate.rate(), 8_000_000);
        rate.share(16_000_000);
        assert_eq!(rate.rate(), 16_000_000);
        rate.share(1);
        assert_eq!(rate.rate(), FLOOR);
    }
    #[test]
    fn gives_way_to_trouble_and_returns_step_by_step() {
        let start = Instant::now();
        let mut rate = RelayRate::new(10_000_000, start);
        rate.observe(0.2, 0.05, after(start, 1));
        assert_eq!(rate.rate(), 10_000_000, "the first reports are still old");
        rate.observe(0.2, 0.05, after(start, 4));
        assert_eq!(rate.rate(), 7_000_000);
        // A larger share does not undo that at once.
        rate.share(16_000_000);
        assert_eq!(rate.rate(), 7_000_000);
        // Late packets count like lost ones.
        rate.observe(0.0, 0.4, after(start, 8));
        assert_eq!(rate.rate(), 4_900_000);
        for second in 9..60 {
            rate.observe(0.0, 0.05, after(start, second));
        }
        assert_eq!(rate.rate(), 16_000_000);
        for second in 60..200 {
            rate.observe(1.0, 0.05, after(start, second));
        }
        assert_eq!(rate.rate(), FLOOR);
    }
    #[test]
    fn the_budget_holds_whatever_the_pictures_weigh() {
        let start = Instant::now() + Duration::from_secs(10);
        let mut budget = Budget::default();
        let (mut sent, mut pictures) = (0usize, 0);
        // Ten seconds of pictures of 50 KB, tried 100 times a second, at 2 Mbit/s.
        for step in 0..1000u64 {
            let now = start + Duration::from_millis(step * 10);
            if !budget.spent(now) {
                budget.sent(50_000, 2_000_000, now);
                sent += 50_000;
                pictures += 1;
            }
        }
        // Ten seconds, the half second saved up, and the picture that crosses the line.
        assert!(sent * 8 <= 2_000_000 * 21 / 2 + 50_000 * 8, "{sent} bytes");
        assert!(pictures > 45, "{pictures} pictures");
        // Small pictures never wait.
        let mut budget = Budget::default();
        for step in 0..600u64 {
            let now = start + Duration::from_millis(step * 16);
            assert!(!budget.spent(now));
            budget.sent(2_000, 2_000_000, now);
        }
    }
    #[test]
    fn finds_relayed_candidates_only() {
        assert_eq!(
            relay_address(
                "candidate:1 1 udp 41885439 203.0.113.9 49210 typ relay raddr 0.0.0.0 rport 0"
            ),
            Some(("203.0.113.9".into(), 49210))
        );
        assert_eq!(
            relay_address("candidate:1 1 udp 1 192.0.2.4 5000 typ host"),
            None
        );
        assert_eq!(relay_address("typ relay"), None);
        assert_eq!(relay_address(""), None);
    }
}
