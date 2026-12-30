//! Picks the video quality for a session from what the network and this computer can sustain.
//!
//! A pure state machine: it is fed receiver reports (loss, round-trip time) and the time the encoder
//! spent per frame, and answers with a quality tier. Steps down quickly when the link or the CPU is
//! struggling, steps up slowly and one tier at a time so quality does not oscillate.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// Best first. The session starts at `START`, which matches the previous fixed configuration.
pub const TIERS: [Tier; 5] = [
    Tier {
        width: 1920,
        height: 1080,
        fps: 30,
        bitrate: 6_000_000,
    },
    Tier {
        width: 1280,
        height: 720,
        fps: 30,
        bitrate: 2_500_000,
    },
    Tier {
        width: 1280,
        height: 720,
        fps: 20,
        bitrate: 1_200_000,
    },
    Tier {
        width: 960,
        height: 540,
        fps: 15,
        bitrate: 600_000,
    },
    Tier {
        width: 640,
        height: 360,
        fps: 10,
        bitrate: 300_000,
    },
];
pub const START: usize = 1;

/// The same tier for all displays in one picture: shaped like the desktop, so no part of the picture is spent on black
/// bars, and with twice the pixels, because each display gets only a share of them. Never larger than the desktop
/// itself or than what the encoder takes.
pub fn for_all_displays(tier: Tier, (width, height): (u32, u32)) -> Tier {
    let (w, h) = (f64::from(width.max(2)), f64::from(height.max(2)));
    let wanted = f64::from(tier.width) * f64::from(tier.height) * 2.0;
    let scale = (wanted / (w * h))
        .sqrt()
        .min(3840.0 / w)
        .min(2160.0 / h)
        .min(1.0);
    let even = |value: f64| ((value * scale) as u32 & !1).max(2);
    Tier {
        width: even(w),
        height: even(h),
        fps: tier.fps,
        bitrate: tier.bitrate / 2 * 3,
    }
}

/// The frame rate actually encoded for a tier. A graphics-card encoder runs the 30 fps tiers at 60 fps, which halves
/// how old the picture is before it is encoded and makes pointer movement follow the hand more closely; a software
/// encoder keeps the tier's rate so the computer is not overloaded. The cost controller still steps down if even the
/// conversion cannot keep up.
pub fn encoded_fps(tier: Tier, hardware: bool) -> u32 {
    if hardware && tier.fps >= 30 {
        60
    } else {
        tier.fps
    }
}

/// The host's share of the delay per frame, summarised every 10 seconds for the session log: capturing and converting
/// the picture, and encoding it. Counts and milliseconds only, never pixels.
#[derive(Default)]
pub struct FrameTiming {
    since: Option<Instant>,
    frames: u32,
    convert: Duration,
    encode: Duration,
    worst: Duration,
}

impl FrameTiming {
    pub fn record(
        &mut self,
        convert: Duration,
        encode: Duration,
        fps: u32,
        now: Instant,
    ) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        self.convert += convert;
        self.encode += encode;
        self.worst = self.worst.max(convert + encode);
        if now.duration_since(since) < Duration::from_secs(10) {
            return None;
        }
        let per = |total: Duration| total.as_secs_f64() * 1000.0 / f64::from(self.frames);
        let summary = format!(
            "Video timing: {} frames at {fps} fps target; capture+convert {:.1} ms, encode {:.1} ms, slowest frame {:.1} ms.",
            self.frames,
            per(self.convert),
            per(self.encode),
            self.worst.as_secs_f64() * 1000.0
        );
        *self = Self::default();
        self.since = Some(now);
        Some(summary)
    }
}

const GOOD_BEFORE_UPGRADE: Duration = Duration::from_secs(12);
const HOLD_AFTER_CHANGE: Duration = Duration::from_secs(4);
/// The first pictures of a new quality say little about what it costs.
const COST_SETTLES: Duration = Duration::from_secs(2);
/// A better picture that this computer could not carry for this long was too much for it.
const TOO_MUCH: Duration = Duration::from_secs(20);
const LONGEST_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Fraction of packets lost since the last report, 0.0 to 1.0.
    pub loss: f64,
    /// Round-trip time in seconds.
    pub rtt: f64,
}

pub struct Controller {
    tier: usize,
    changed: Instant,
    good_since: Option<Instant>,
    bad: u32,
    /// When it last went up, and how long the line must be good before it does so again.
    went_up: Option<Instant>,
    wait: Duration,
}

impl Controller {
    pub fn new(now: Instant) -> Self {
        Self {
            tier: START,
            changed: now,
            good_since: None,
            bad: 0,
            went_up: None,
            wait: GOOD_BEFORE_UPGRADE,
        }
    }

    /// Down because this computer cannot do more. Soon after going up that was one step too many, so the next try waits
    /// twice as long.
    fn too_much(&mut self, tier: usize, now: Instant) -> Option<Tier> {
        let at_once = self
            .went_up
            .is_some_and(|at| now.duration_since(at) < TOO_MUCH);
        self.wait = if at_once {
            (self.wait * 2).min(LONGEST_WAIT)
        } else {
            GOOD_BEFORE_UPGRADE
        };
        self.move_to(tier, now)
    }

    #[cfg(test)]
    pub fn tier(&self) -> Tier {
        TIERS[self.tier]
    }

    fn move_to(&mut self, tier: usize, now: Instant) -> Option<Tier> {
        if tier == self.tier {
            return None;
        }
        self.went_up = (tier < self.tier).then_some(now);
        self.tier = tier;
        self.changed = now;
        self.good_since = None;
        self.bad = 0;
        Some(TIERS[tier])
    }

    /// Takes over a quality chosen elsewhere: by the viewer whose picture this one shares.
    pub fn follow(&mut self, tier: usize, now: Instant) {
        if tier >= TIERS.len() {
            return;
        }
        if tier > self.tier {
            self.too_much(tier, now);
        } else {
            self.move_to(tier, now);
        }
    }

    /// Whether the line has been good for a while, so that a better picture may be tried together with others.
    pub fn is_clear(&self, now: Instant) -> bool {
        self.good_since
            .is_some_and(|since| now.duration_since(since) >= HOLD_AFTER_CHANGE)
    }

    /// Whether one that takes another viewer's picture may go for a better one by itself: this computer then encodes both,
    /// so it waits until the other one could long have done so, and until there is room for both.
    pub fn may_leave_for_better(&self, busy: f64, now: Instant) -> bool {
        self.good_since
            .is_some_and(|since| now.duration_since(since) >= 3 * self.wait)
            && self.may_upgrade_beside(busy)
    }

    /// Network feedback. Returns the new tier when it changes.
    pub fn observe(&mut self, sample: Sample, now: Instant, allow_up: bool) -> Option<Tier> {
        let congested = sample.loss > 0.05 || sample.rtt > 0.45;
        let strained = sample.loss > 0.02 || sample.rtt > 0.25;
        if congested || strained {
            self.good_since = None;
            self.bad += if congested { 2 } else { 1 };
        } else {
            self.bad = self.bad.saturating_sub(1);
            self.good_since.get_or_insert(now);
        }
        if self.bad >= 2 && self.tier + 1 < TIERS.len() {
            // Severe loss drops two tiers at once; a pair of mild reports drops one.
            let step = if sample.loss > 0.12 { 2 } else { 1 };
            return self.move_to((self.tier + step).min(TIERS.len() - 1), now);
        }
        let clean = sample.loss < 0.01 && sample.rtt < 0.15;
        if clean
            && allow_up
            && self.tier > 0
            && now.duration_since(self.changed) >= HOLD_AFTER_CHANGE
            && self
                .good_since
                .is_some_and(|since| now.duration_since(since) >= self.wait)
        {
            return self.move_to(self.tier - 1, now);
        }
        None
    }

    /// The line was full and carried this much: straight to the best picture it can take, not one step at a time.
    pub fn observe_full(&mut self, carried: u32, now: Instant) -> Option<Tier> {
        let most = carried / 100 * 85;
        let fits = TIERS
            .iter()
            .position(|tier| tier.bitrate <= most)
            .unwrap_or(TIERS.len() - 1);
        (fits > self.tier)
            .then(|| self.move_to(fits, now))
            .flatten()
    }

    /// Encoding cost. `busy` is the average share of the frame interval spent converting and
    /// encoding. Above this the computer, not the network, is the limit, so quality steps down
    /// and the controller does not climb back into a tier it cannot sustain.
    pub fn observe_cost(&mut self, busy: f64, now: Instant) -> Option<Tier> {
        if busy > 0.85
            && self.tier + 1 < TIERS.len()
            && now.duration_since(self.changed) >= COST_SETTLES
        {
            return self.too_much(self.tier + 1, now);
        }
        None
    }

    /// True when moving up would put the encoder over budget at the higher tier's frame rate.
    pub fn may_upgrade_for_cost(&self, busy: f64) -> bool {
        self.upgraded_cost(busy).is_some_and(|cost| cost < 0.7)
    }
    fn may_upgrade_beside(&self, busy: f64) -> bool {
        self.upgraded_cost(busy)
            .is_some_and(|cost| cost + busy < 0.7)
    }
    fn upgraded_cost(&self, busy: f64) -> Option<f64> {
        if self.tier == 0 {
            return None;
        }
        let up = TIERS[self.tier - 1];
        let now = TIERS[self.tier];
        // Cost scales roughly with pixels and frame rate.
        let scale = (f64::from(up.width) * f64::from(up.height) * f64::from(up.fps))
            / (f64::from(now.width) * f64::from(now.height) * f64::from(now.fps));
        Some(busy * scale)
    }
}

/// Spares a screen where nothing moves: a changed picture goes out at the frame rate, one that has not changed for two
/// seconds five times a second. Until then it is repeated at the full rate, while it still gets sharper.
pub struct Rest {
    version: Option<u64>,
    changed: Instant,
    sent: Instant,
}
impl Rest {
    const AFTER: Duration = Duration::from_secs(2);
    const INTERVAL: Duration = Duration::from_millis(200);

    pub fn new(now: Instant) -> Self {
        Self {
            version: None,
            changed: now,
            sent: now,
        }
    }
    /// Whether to send a picture now. `version` counts the changes on the screen; `asked` is a viewer that lost the
    /// picture and does not wait.
    pub fn send(&mut self, version: u64, asked: bool, now: Instant) -> bool {
        if self.version.replace(version) != Some(version) {
            self.changed = now;
        }
        let still = now.duration_since(self.changed) >= Self::AFTER;
        if still && !asked && now.duration_since(self.sent) < Self::INTERVAL {
            return false;
        }
        self.sent = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_displays_get_a_picture_shaped_like_the_desktop() {
        // A wide display beside an upright one.
        let desktop = (3000, 1920);
        for tier in TIERS {
            let shaped = for_all_displays(tier, desktop);
            assert!(shaped.width.is_multiple_of(2) && shaped.height.is_multiple_of(2));
            assert!(shaped.width <= 3000 && shaped.height <= 1920);
            let ratio = f64::from(shaped.width) / f64::from(shaped.height);
            assert!((ratio - 3000.0 / 1920.0).abs() < 0.02, "{shaped:?}");
            assert!(shaped.width * shaped.height > tier.width * tier.height);
        }
        // Never larger than the desktop, nor than the encoder takes.
        assert_eq!(for_all_displays(TIERS[0], (1600, 600)).width, 1600);
        let huge = for_all_displays(TIERS[0], (32000, 2160));
        assert!(huge.width <= 3840 && huge.height >= 2);
    }

    fn at(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }
    const GOOD: Sample = Sample {
        loss: 0.0,
        rtt: 0.04,
    };

    #[test]
    fn frame_timing_summarises_every_ten_seconds_then_starts_again() {
        let t0 = Instant::now();
        let mut timing = FrameTiming::default();
        let ms = Duration::from_millis;
        assert_eq!(timing.record(ms(4), ms(6), 60, t0), None);
        assert_eq!(timing.record(ms(6), ms(4), 60, at(t0, 5)), None);
        let summary = timing.record(ms(5), ms(5), 60, at(t0, 10)).unwrap();
        assert_eq!(
            summary,
            "Video timing: 3 frames at 60 fps target; capture+convert 5.0 ms, encode 5.0 ms, slowest frame 10.0 ms."
        );
        assert_eq!(timing.record(ms(1), ms(1), 60, at(t0, 11)), None);
    }

    #[test]
    fn a_graphics_encoder_doubles_the_smooth_tiers_and_software_keeps_their_rate() {
        assert_eq!(encoded_fps(TIERS[0], true), 60);
        assert_eq!(encoded_fps(TIERS[1], true), 60);
        assert_eq!(encoded_fps(TIERS[1], false), 30);
        assert_eq!(encoded_fps(TIERS[2], true), 20);
        assert_eq!(encoded_fps(TIERS[4], true), 10);
    }

    #[test]
    fn starts_at_the_previous_fixed_quality() {
        let controller = Controller::new(Instant::now());
        assert_eq!(controller.tier().width, 1280);
        assert_eq!(controller.tier().bitrate, 2_500_000);
    }

    #[test]
    fn steps_down_after_two_bad_reports_and_two_tiers_for_heavy_loss() {
        let t0 = Instant::now();
        let mut controller = Controller::new(t0);
        let mild = Sample {
            loss: 0.03,
            rtt: 0.1,
        };
        assert_eq!(controller.observe(mild, at(t0, 2), true), None);
        assert_eq!(controller.observe(mild, at(t0, 4), true), Some(TIERS[2]));
        let heavy = Sample {
            loss: 0.2,
            rtt: 0.1,
        };
        assert_eq!(controller.observe(heavy, at(t0, 6), true), Some(TIERS[4]));
        assert_eq!(
            controller.observe(heavy, at(t0, 8), true),
            None,
            "already lowest"
        );
    }

    #[test]
    fn steps_up_slowly_one_tier_at_a_time_and_only_when_clean() {
        let t0 = Instant::now();
        let mut controller = Controller::new(t0);
        for second in 0..11 {
            assert_eq!(controller.observe(GOOD, at(t0, second), true), None);
        }
        assert_eq!(controller.observe(GOOD, at(t0, 13), true), Some(TIERS[0]));
        // Nothing above the best tier.
        assert_eq!(controller.observe(GOOD, at(t0, 40), true), None);
    }

    #[test]
    fn a_bad_report_resets_the_climb() {
        let t0 = Instant::now();
        let mut controller = Controller::new(t0);
        for second in 0..8 {
            controller.observe(GOOD, at(t0, second), true);
        }
        let blip = Sample {
            loss: 0.03,
            rtt: 0.1,
        };
        controller.observe(blip, at(t0, 9), true);
        assert_eq!(controller.observe(GOOD, at(t0, 14), true), None);
        assert_eq!(controller.observe(GOOD, at(t0, 20), true), None);
        assert_eq!(controller.observe(GOOD, at(t0, 27), true), Some(TIERS[0]));
    }

    #[test]
    fn an_overloaded_computer_steps_down_and_blocks_costly_upgrades() {
        let t0 = Instant::now();
        let mut controller = Controller::new(t0);
        assert_eq!(controller.observe_cost(0.5, t0), None);
        assert_eq!(
            controller.observe_cost(0.95, at(t0, 1)),
            None,
            "settles first"
        );
        assert_eq!(controller.observe_cost(0.95, at(t0, 2)), Some(TIERS[2]));
        // 1280x720@20 busy 0.6 would be 0.6 * 1.5 = 0.9 of a frame at 720p30.
        assert!(!controller.may_upgrade_for_cost(0.6));
        assert!(controller.may_upgrade_for_cost(0.3));
    }

    #[test]
    fn a_step_too_many_is_tried_again_ever_later() {
        let start = Instant::now();
        let mut controller = Controller::new(start);
        let mut now = 0;
        for wait in [12, 24, 48, 96, 120, 120] {
            controller.observe(GOOD, at(start, now), true);
            assert_eq!(
                controller.observe(GOOD, at(start, now + wait - 1), true),
                None
            );
            now += wait;
            assert_eq!(
                controller.observe(GOOD, at(start, now), true),
                Some(TIERS[0])
            );
            // The first moments at a new quality do not count.
            assert_eq!(controller.observe_cost(0.95, at(start, now + 1)), None);
            now += 3;
            assert_eq!(
                controller.observe_cost(0.95, at(start, now)),
                Some(TIERS[1])
            );
            assert_eq!(controller.observe_cost(0.95, at(start, now + 1)), None);
        }
        // Went well for a while: a new load is a new matter.
        controller.observe(GOOD, at(start, now), true);
        now += 120;
        assert!(controller.observe(GOOD, at(start, now), true).is_some());
        now += 60;
        assert!(controller.observe_cost(0.95, at(start, now)).is_some());
        controller.observe(GOOD, at(start, now), true);
        assert!(controller
            .observe(GOOD, at(start, now + 12), true)
            .is_some());
    }

    #[test]
    fn who_shares_a_picture_follows_and_leaves_it_only_with_room_for_both() {
        let start = Instant::now();
        let mut controller = Controller::new(start);
        assert!(!controller.is_clear(at(start, 60)), "nothing known yet");
        controller.observe(GOOD, at(start, 1), false);
        assert!(!controller.is_clear(at(start, 4)));
        assert!(controller.is_clear(at(start, 5)));
        assert!(!controller.may_leave_for_better(0.1, at(start, 30)));
        assert!(controller.may_leave_for_better(0.1, at(start, 37)));
        // 0.25 alone could go up (0.56), but not beside the picture it leaves.
        assert!(controller.may_upgrade_for_cost(0.25));
        assert!(!controller.may_leave_for_better(0.25, at(start, 37)));
        controller.follow(3, at(start, 38));
        assert_eq!(controller.tier(), TIERS[3]);
        assert!(!controller.is_clear(at(start, 60)), "starts over");
        controller.follow(TIERS.len(), at(start, 39));
        assert_eq!(controller.tier(), TIERS[3]);
    }

    #[test]
    fn a_full_line_goes_straight_to_what_it_carries() {
        let now = Instant::now();
        let mut control = Controller::new(now);
        assert_eq!(control.observe_full(8_000_000, now), None, "never up");
        assert_eq!(control.observe_full(1_000_000, now), Some(TIERS[3]));
        assert_eq!(control.observe_full(1_000_000, now), None);
        assert_eq!(control.observe_full(10_000, now), Some(TIERS[4]));
    }
    #[test]
    fn a_still_screen_is_sent_seldom_and_a_change_at_once() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut rest = Rest::new(start);
        for ms in (0..2000).step_by(33) {
            assert!(rest.send(7, false, at(ms)), "still getting sharper");
        }
        let sent = (2000..8000)
            .step_by(10)
            .filter(|ms| rest.send(7, false, at(*ms)))
            .count();
        assert!((28..=31).contains(&sent), "{sent}");
        // In the middle of a rest.
        assert!(!rest.send(7, false, at(8001)));
        assert!(rest.send(7, true, at(8002)), "the viewer lost it");
        assert!(rest.send(8, false, at(8003)), "a change");
        assert!(rest.send(8, false, at(8035)));
    }
}
