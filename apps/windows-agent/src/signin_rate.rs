//! ADR 0079: how much of the relay the picture of a relayed connection may use. The server divides the relay between the
//! connections that use it; within that share, the rate gives way when packets get lost or late.
//!
//! A direct connection has no share to keep to, but its path can fill up just the same (a busy Wi-Fi, a mobile
//! connection): it gets the same rate, starting at the ceiling, and holds nothing back until trouble is seen.
use std::time::{Duration, Instant};

/// Lost or late packets push the picture no lower than this: some lines lose packets at any rate.
pub(crate) const FLOOR: u32 = 1_000_000;
/// A line that was measured to be full can carry less than that.
const LEAST: u32 = 400_000;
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
    /// A direct connection: no share from the server, so a rate back at the ceiling means no limit at all.
    direct: bool,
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
            direct: false,
        }
    }
    /// A direct connection's rate: the ceiling, given way only when its own path shows trouble.
    pub(crate) fn direct(now: Instant) -> Self {
        Self {
            direct: true,
            ..Self::new(CEILING, now)
        }
    }
    /// The rate itself; the picture is held to `limit`.
    #[cfg(test)]
    fn rate(&self) -> u32 {
        self.rate
    }
    /// What the picture is held to: 0 for no limit, which is a direct connection whose path has had no trouble, or
    /// has come back from it. The encoder then keeps the rate of what is on screen, as before.
    pub(crate) fn limit(&self) -> u32 {
        if self.direct && self.rate >= CEILING {
            0
        } else {
            self.rate
        }
    }
    /// The server's new division: less takes effect at once; more is reached step by step if the path had trouble.
    pub(crate) fn share(&mut self, share: u32) {
        // A share means the connection now goes through the relay; what the path taught stays.
        self.direct = false;
        let share = share.clamp(FLOOR, CEILING);
        self.rate = if self.rate == self.share {
            share
        } else {
            self.rate.min(share)
        };
        self.share = share;
    }
    /// The line was full and carried this much. At most half is given up at once: a short stop on a good Wi-Fi looks the
    /// same, and the pictures wait until the line is free either way.
    pub(crate) fn full(&mut self, carried: u32, now: Instant) {
        let next = (carried / 100 * 85)
            .max(self.rate / 2)
            .clamp(LEAST, self.rate.max(LEAST));
        self.rate = next;
        self.changed = now;
        self.good_since = None;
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
            (self.rate / 10 * 7).max(FLOOR.min(self.rate))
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
    fn a_direct_connection_is_unlimited_until_its_path_has_trouble() {
        let start = Instant::now();
        let mut rate = RelayRate::direct(start);
        assert_eq!(rate.limit(), 0, "nothing held back on a good path");
        for second in 1..30 {
            rate.observe(0.0, 0.01, after(start, second));
        }
        assert_eq!(rate.limit(), 0, "a good path never adds a limit");
        // 5 % loss, as on a poor mobile connection: the picture gives way within seconds.
        rate.observe(0.05, 0.01, after(start, 30));
        assert_eq!(rate.limit(), 11_200_000);
        for second in 31..60 {
            rate.observe(0.05, 0.01, after(start, second));
        }
        assert_eq!(rate.limit(), FLOOR, "down to the floor, never below");
        // Late packets with no loss count as trouble too.
        let mut late = RelayRate::direct(start);
        late.observe(0.0, 0.02, after(start, 1));
        late.observe(0.0, 0.5, after(start, 4));
        assert_eq!(late.limit(), 11_200_000);
        // Back to good: step by step up to the ceiling, where the limit goes away again.
        for second in 60..200 {
            rate.observe(0.0, 0.01, after(start, second));
        }
        assert_eq!(rate.rate(), CEILING);
        assert_eq!(rate.limit(), 0);
    }
    #[test]
    fn a_full_line_halves_until_it_fits_and_loss_alone_goes_no_lower_than_before() {
        let start = Instant::now();
        let mut rate = RelayRate::direct(start);
        for second in 1..=5 {
            rate.full(700_000, after(start, second));
        }
        assert_eq!(rate.limit(), 595_000);
        rate.full(10_000, after(start, 6));
        assert_eq!(rate.limit(), LEAST);
        rate.observe(0.05, 0.01, after(start, 10));
        assert_eq!(rate.limit(), LEAST);
        for second in 11..18 {
            rate.observe(0.0, 0.01, after(start, second));
        }
        assert!(rate.limit() > LEAST, "it comes back");
    }
    #[test]
    fn a_direct_connection_that_turns_relayed_keeps_to_the_share() {
        let start = Instant::now();
        let mut rate = RelayRate::direct(start);
        rate.share(6_000_000);
        assert_eq!(rate.limit(), 6_000_000);
        rate.share(16_000_000);
        assert_eq!(
            rate.limit(),
            16_000_000,
            "a relayed connection is always held to its share"
        );
        // What the direct path taught is kept when the share arrives.
        let mut taught = RelayRate::direct(start);
        taught.observe(0.2, 0.01, after(start, 4));
        assert_eq!(taught.limit(), 11_200_000);
        taught.share(16_000_000);
        assert_eq!(taught.limit(), 11_200_000);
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
