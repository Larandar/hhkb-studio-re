//! Zone and gesture recogniser for the gesture pads (tap, hold, slide steps).
//!
//! Pure logic on top of the polled pad samples: the driver feeds one
//! [`Sample`] per valid poll and gets back the gestures it completed. The
//! centroid unit is the raw frame centroid, `0..=64` at the default scale.
//! [`position`] and [`edge`] map a gesture to the virtual key it presses.
//!
//! Timing is counted from the first polled touched sample (the INT edge), not
//! from physical contact. Measured: a pad needs 3 detections plus 20-30 ms
//! before it raises INT, the shortest touch that registers is about 60 ms on
//! an awake pad, 370 ms from light sleep and 570 ms from deep sleep. Polls
//! come every 10 ms. Every default below tagged (guess) is unmeasured.

use crate::touchpad::{PadFrame, DEFAULT_SCALE, PAD_COUNT};

/// Most zones one pad can be split into.
pub const MAX_ZONES: usize = 6;
/// Largest logical centroid.
const SCALE: i16 = DEFAULT_SCALE;

/// (guess) First position after a wake is rough; the pad needs 20-30 ms after
/// 3 detections before INT (measured) and polls are 10 ms (measured).
pub const DEFAULT_SETTLE_MS: u16 = 30;
/// (guess) Touch time before a hold starts, counted from the first polled
/// touched sample, not from physical contact.
pub const DEFAULT_HOLD_MS: u16 = 500;
/// (guess) Longest touch that still taps; stays below the hold time. Counted
/// from the first polled touched sample; physical contact is longer by the
/// pad detection latency (measured: ~60 ms awake, ~370 ms light sleep, ~570 ms
/// deep sleep for the shortest registering touch).
pub const DEFAULT_TAP_MAX_MS: u16 = 250;
/// (guess) Distance from the landing position that makes a touch a slide,
/// in centroid units (of 64).
pub const DEFAULT_SLIDE_THRESHOLD: u8 = 6;
/// (guess) Extra distance past a zone boundary before a slide changes zone,
/// in centroid units.
pub const DEFAULT_HYSTERESIS: u8 = 2;

/// Per-pad zone layout and gesture timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneConfig {
    /// Number of zones, `1..=MAX_ZONES`. Out of range is clamped by `validated()`.
    pub zones: u8,
    /// Upper bounds (exclusive, logical centroid units, strictly ascending) of
    /// zones `0..zones-1`; later entries are ignored. Zone `i` is
    /// `[bounds[i-1], bounds[i])`; the last zone runs to 64 inclusive.
    pub bounds: [u8; MAX_ZONES - 1],
    /// Mirror the strip: logical = 64 - centroid before anything else. Zone 0
    /// is then the physically other end and "forward" flips with it.
    pub reversed: bool,
    /// Touch time that starts a hold.
    pub hold_ms: u16,
    /// Longest touch that still taps; must stay below `hold_ms`.
    pub tap_max_ms: u16,
    /// Distance from the landing position that makes a slide.
    pub slide_threshold: u8,
    /// Time after the first sample before the landing position is taken.
    pub settle_ms: u16,
    /// Extra distance past a boundary before a slide changes zone.
    pub hysteresis: u8,
}

impl ZoneConfig {
    /// Equal-width zones over 0..64 with the `DEFAULT_*` constants, not reversed.
    pub const fn even(zones: u8) -> Self {
        let n = if zones < 1 {
            1
        } else if zones > MAX_ZONES as u8 {
            MAX_ZONES as u8
        } else {
            zones
        };
        let mut bounds = [SCALE as u8; MAX_ZONES - 1];
        let mut i = 0;
        while i + 1 < n as usize {
            bounds[i] = ((SCALE as u16 * (i as u16 + 1)) / n as u16) as u8;
            i += 1;
        }
        Self {
            zones: n,
            bounds,
            reversed: false,
            hold_ms: DEFAULT_HOLD_MS,
            tap_max_ms: DEFAULT_TAP_MAX_MS,
            slide_threshold: DEFAULT_SLIDE_THRESHOLD,
            settle_ms: DEFAULT_SETTLE_MS,
            hysteresis: DEFAULT_HYSTERESIS,
        }
    }

    /// Same config with the strip mirrored or not.
    pub const fn reversed(self, reversed: bool) -> Self {
        Self { reversed, ..self }
    }

    /// Clamp zones to `1..=6`, force bounds strictly ascending and `<= 64`,
    /// shrink the hysteresis until a slide can cross the first and the last
    /// bound inside `0..=64`, and force `tap_max_ms < hold_ms`
    /// (`hold_ms = tap_max_ms + 1` if not).
    /// Never panics.
    pub fn validated(mut self) -> Self {
        self.zones = self.zones.clamp(1, MAX_ZONES as u8);
        let used = self.zones as usize - 1;
        let mut prev = 0u8;
        for i in 0..used {
            // Leave room for the bounds still to come so all stay <= 64.
            let max = SCALE as u8 - (used - 1 - i) as u8;
            self.bounds[i] = self.bounds[i].clamp(prev + 1, max);
            prev = self.bounds[i];
        }
        if used > 0 {
            // `track` steps forward at `bound + h` and back below `bound - h`;
            // both must be reachable on the strip.
            let room_low = self.bounds[0] - 1;
            let room_high = SCALE as u8 - self.bounds[used - 1];
            self.hysteresis = self.hysteresis.min(room_low).min(room_high);
        }
        if self.hold_ms <= self.tap_max_ms {
            self.hold_ms = self.tap_max_ms.saturating_add(1);
            if self.hold_ms <= self.tap_max_ms {
                self.tap_max_ms = self.hold_ms - 1;
            }
        }
        self
    }

    /// Logical centroid: clamped to `0..=64`, then mirrored when reversed.
    fn logical(&self, centroid: i16) -> i16 {
        let c = centroid.clamp(0, SCALE);
        if self.reversed {
            SCALE - c
        } else {
            c
        }
    }

    /// Zone of an already logical centroid (no hysteresis).
    fn zone_of_logical(&self, logical: i16) -> u8 {
        let used = (self.zones.clamp(1, MAX_ZONES as u8) - 1) as usize;
        let mut z = 0;
        while z < used && logical >= i16::from(self.bounds[z]) {
            z += 1;
        }
        z as u8
    }

    /// Zone of a raw centroid (clamp, mirror, then bounds; no hysteresis).
    pub fn zone_of(&self, centroid: i16) -> u8 {
        self.zone_of_logical(self.logical(centroid))
    }
}

impl Default for ZoneConfig {
    fn default() -> Self {
        Self::even(3)
    }
}

/// Kind of recognised gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GestureKind {
    /// Short touch released in its landing zone.
    Tap = 0,
    /// Touch held still past the hold time.
    HoldStart = 1,
    /// A hold ended (release, slide, cancel or loss).
    HoldEnd = 2,
    /// Slide entered the next higher zone.
    SlideForward = 3,
    /// Slide entered the next lower zone.
    SlideBack = 4,
}

impl GestureKind {
    /// Short console name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tap => "tap",
            Self::HoldStart => "hold_start",
            Self::HoldEnd => "hold_end",
            Self::SlideForward => "slide_fwd",
            Self::SlideBack => "slide_back",
        }
    }
}

/// One gesture. `zone` is the zone just entered for slide steps and the
/// landing zone for tap and hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gesture {
    pub kind: GestureKind,
    pub zone: u8,
}

/// What the driver has on one valid poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// A finger is down.
    pub touched: bool,
    /// Raw centroid (`0..=64` at the default scale).
    pub centroid: i16,
    /// More than one finger is down.
    pub two_finger: bool,
}

impl Sample {
    /// Sample of a parsed live frame.
    pub fn from_frame(f: &PadFrame) -> Self {
        Self {
            touched: f.is_touched(),
            centroid: f.centroid,
            two_finger: f.is_two_finger(),
        }
    }
}

/// Fixed-capacity result of one update: at most `MAX_ZONES` entries (a jump
/// across all zones gives 5 steps, and a `HoldEnd` only precedes steps on the
/// call where the hold turns into a slide).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gestures {
    items: [Option<Gesture>; MAX_ZONES],
    len: u8,
}

impl Gestures {
    fn push(&mut self, kind: GestureKind, zone: u8) {
        if let Some(slot) = self.items.get_mut(self.len as usize) {
            *slot = Some(Gesture { kind, zone });
            self.len += 1;
        }
    }

    /// Number of gestures.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// True when nothing was recognised.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Gestures in the order they happened.
    pub fn iter(&self) -> impl Iterator<Item = Gesture> + '_ {
        self.items[..self.len as usize].iter().flatten().copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// Touch started, landing position not taken yet.
    Settling,
    /// Landing taken, waiting for release, hold or slide.
    Pending,
    Holding,
    Slide,
    /// Two fingers seen: silent until the finger lifts.
    Cancelled,
}

/// Per-pad gesture state machine. Feed it every valid poll.
pub struct ZoneRecognizer {
    cfg: ZoneConfig,
    state: State,
    t0: u64,
    /// Logical landing position (the last sample while settling).
    landing_pos: i16,
    landing_zone: u8,
    /// Slide zone with hysteresis.
    zone: u8,
}

impl ZoneRecognizer {
    /// Recogniser for `cfg` (stored validated).
    pub fn new(cfg: ZoneConfig) -> Self {
        Self {
            cfg: cfg.validated(),
            state: State::Idle,
            t0: 0,
            landing_pos: 0,
            landing_zone: 0,
            zone: 0,
        }
    }

    /// The validated config in use.
    pub fn config(&self) -> &ZoneConfig {
        &self.cfg
    }

    /// True when no touch is being tracked.
    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    /// Pad lost, detach or any forced release: `HoldEnd` if a hold is active,
    /// nothing else (no tap). Back to idle.
    pub fn lost(&mut self) -> Gestures {
        let mut out = Gestures::default();
        if self.state == State::Holding {
            out.push(GestureKind::HoldEnd, self.landing_zone);
        }
        self.state = State::Idle;
        out
    }

    /// Track the slide zone for `logical`, one step per zone crossed.
    fn track(&mut self, logical: i16, out: &mut Gestures) {
        let used = self.cfg.zones.clamp(1, MAX_ZONES as u8) - 1;
        let h = i16::from(self.cfg.hysteresis);
        while self.zone < used && logical >= i16::from(self.cfg.bounds[self.zone as usize]) + h {
            self.zone += 1;
            out.push(GestureKind::SlideForward, self.zone);
        }
        while self.zone > 0 && logical < i16::from(self.cfg.bounds[self.zone as usize - 1]) - h {
            self.zone -= 1;
            out.push(GestureKind::SlideBack, self.zone);
        }
    }

    /// One valid poll at `now_ms` (monotonic ms). Not-touched samples are a
    /// release.
    pub fn update(&mut self, now_ms: u64, s: Sample) -> Gestures {
        let mut out = Gestures::default();
        let logical = self.cfg.logical(s.centroid);
        let elapsed = now_ms.saturating_sub(self.t0);

        if self.state == State::Idle {
            if !s.touched {
                return out;
            }
            if s.two_finger {
                self.state = State::Cancelled;
                return out;
            }
            self.t0 = now_ms;
            self.state = State::Settling;
            self.landing_pos = logical;
            self.landing_zone = self.cfg.zone_of_logical(logical);
        }
        let elapsed = if self.state == State::Settling && self.t0 == now_ms {
            0
        } else {
            elapsed
        };

        if !s.touched {
            match self.state {
                State::Settling | State::Pending => {
                    if elapsed <= u64::from(self.cfg.tap_max_ms) {
                        out.push(GestureKind::Tap, self.landing_zone);
                    }
                }
                State::Holding => out.push(GestureKind::HoldEnd, self.landing_zone),
                _ => {}
            }
            self.state = State::Idle;
            return out;
        }

        if s.two_finger && self.state != State::Cancelled {
            if self.state == State::Holding {
                out.push(GestureKind::HoldEnd, self.landing_zone);
            }
            self.state = State::Cancelled;
            return out;
        }

        let moved = (logical - self.landing_pos).unsigned_abs() >= u16::from(self.cfg.slide_threshold);
        match self.state {
            State::Settling => {
                self.landing_pos = logical;
                self.landing_zone = self.cfg.zone_of_logical(logical);
                if elapsed >= u64::from(self.cfg.settle_ms) {
                    self.state = State::Pending;
                }
            }
            State::Pending | State::Holding => {
                if moved {
                    if self.state == State::Holding {
                        out.push(GestureKind::HoldEnd, self.landing_zone);
                    }
                    self.state = State::Slide;
                    self.zone = self.landing_zone;
                    self.track(logical, &mut out);
                } else if self.state == State::Pending && elapsed >= u64::from(self.cfg.hold_ms) {
                    self.state = State::Holding;
                    out.push(GestureKind::HoldStart, self.landing_zone);
                }
            }
            State::Slide => self.track(logical, &mut out),
            State::Idle | State::Cancelled => {}
        }
        out
    }
}

/// First virtual row; the hardware matrix has rows `0..=6`.
pub const VIRT_ROW_BASE: u8 = 7;
/// Virtual rows, one per pad: row = 7 + pad index (0 S-L, 1 F-L, 2 F-R, 3 S-R).
pub const VIRT_ROWS: usize = PAD_COUNT;
/// Virtual columns, same width as the matrix.
pub const VIRT_COLS: usize = 15;
/// Cols `0..=5`: tap in zone z is col `COL_TAP + z`.
pub const COL_TAP: u8 = 0;
/// Cols `6..=11`: hold in zone z is col `COL_HOLD + z`.
pub const COL_HOLD: u8 = 6;
/// Slide step forward (zone index increasing). Col 14 is reserved.
pub const COL_STEP_FWD: u8 = 12;
/// Slide step back.
pub const COL_STEP_BACK: u8 = 13;
/// Keymap rows: 7 hardware matrix rows plus the virtual ones.
pub const KEYMAP_ROWS: usize = VIRT_ROW_BASE as usize + VIRT_ROWS;
/// (guess) How long a tap or step key stays pressed in ms (RMK's own tap
/// helper uses 10 ms).
pub const TAP_PULSE_MS: u64 = 20;

/// `(row, col)` of a gesture's key. Out of range pad or zone is clamped, so
/// the result always lies in rows 7..=10 and cols 0..=13.
pub fn position(pad: usize, g: Gesture) -> (u8, u8) {
    let row = VIRT_ROW_BASE + pad.min(PAD_COUNT - 1) as u8;
    let zone = g.zone.min(MAX_ZONES as u8 - 1);
    let col = match g.kind {
        GestureKind::Tap => COL_TAP + zone,
        GestureKind::HoldStart | GestureKind::HoldEnd => COL_HOLD + zone,
        GestureKind::SlideForward => COL_STEP_FWD,
        GestureKind::SlideBack => COL_STEP_BACK,
    };
    (row, col)
}

/// How a gesture's key is injected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// Press, `TAP_PULSE_MS`, release.
    Pulse,
    Press,
    Release,
}

/// Tap and slide steps pulse, `HoldStart` presses, `HoldEnd` releases.
pub fn edge(kind: GestureKind) -> Edge {
    match kind {
        GestureKind::Tap | GestureKind::SlideForward | GestureKind::SlideBack => Edge::Pulse,
        GestureKind::HoldStart => Edge::Press,
        GestureKind::HoldEnd => Edge::Release,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GestureKind::*;

    fn g(kind: GestureKind, zone: u8) -> Gesture {
        Gesture { kind, zone }
    }

    fn down(r: &mut ZoneRecognizer, now: u64, c: i16) -> Vec<Gesture> {
        let s = Sample { touched: true, centroid: c, two_finger: false };
        r.update(now, s).iter().collect()
    }

    fn two(r: &mut ZoneRecognizer, now: u64, c: i16) -> Vec<Gesture> {
        let s = Sample { touched: true, centroid: c, two_finger: true };
        r.update(now, s).iter().collect()
    }

    fn up(r: &mut ZoneRecognizer, now: u64) -> Vec<Gesture> {
        let s = Sample { touched: false, centroid: 0, two_finger: false };
        r.update(now, s).iter().collect()
    }

    /// Touch at `c` every 10 ms from `from` to `to` inclusive; all silent.
    fn hold_at(r: &mut ZoneRecognizer, from: u64, to: u64, c: i16) {
        let mut t = from;
        while t <= to {
            assert!(down(r, t, c).is_empty(), "t={t}");
            t += 10;
        }
    }

    fn rec() -> ZoneRecognizer {
        ZoneRecognizer::new(ZoneConfig::default())
    }

    #[test]
    fn validated_clamps() {
        assert_eq!(ZoneConfig { zones: 0, ..ZoneConfig::even(3) }.validated().zones, 1);
        assert_eq!(ZoneConfig { zones: 9, ..ZoneConfig::even(3) }.validated().zones, 6);
        let v = ZoneConfig { zones: 6, bounds: [50, 10, 10, 200, 0], ..ZoneConfig::even(6) }.validated();
        let mut prev = 0;
        for b in v.bounds {
            assert!(b > prev && b <= 64, "{:?}", v.bounds);
            prev = b;
        }
        let v = ZoneConfig { tap_max_ms: 600, hold_ms: 500, ..ZoneConfig::even(3) }.validated();
        assert_eq!((v.tap_max_ms, v.hold_ms), (600, 601));
        let v = ZoneConfig { tap_max_ms: u16::MAX, hold_ms: 5, ..ZoneConfig::even(3) }.validated();
        assert!(v.tap_max_ms < v.hold_ms);
        assert_eq!(ZoneConfig::even(3).validated(), ZoneConfig::even(3));
    }

    #[test]
    fn even_boundaries() {
        for n in 1..=6u8 {
            let c = ZoneConfig::even(n);
            assert_eq!(c.zones, n);
            for i in 0..(n as usize - 1) {
                assert_eq!(c.bounds[i] as usize, 64 * (i + 1) / n as usize);
            }
            assert_eq!(c, c.validated());
            assert_eq!(c.zone_of(0), 0);
            assert_eq!(c.zone_of(64), n - 1);
            for i in 0..(n as usize - 1) {
                let b = c.bounds[i] as i16;
                assert_eq!(c.zone_of(b - 1), i as u8);
                assert_eq!(c.zone_of(b), i as u8 + 1);
            }
        }
        assert_eq!(ZoneConfig::even(0).zones, 1);
        assert_eq!(ZoneConfig::even(9).zones, 6);
    }

    #[test]
    fn zone_of_edges() {
        let c = ZoneConfig::even(3);
        let z: Vec<u8> = [-3, 0, 20, 21, 41, 42, 64, 70].iter().map(|&x| c.zone_of(x)).collect();
        assert_eq!(z, [0, 0, 0, 1, 1, 2, 2, 2]);
        let r = c.reversed(true);
        let z: Vec<u8> = [-3, 0, 22, 23, 43, 44, 64, 70].iter().map(|&x| r.zone_of(x)).collect();
        assert_eq!(z, [2, 2, 2, 1, 1, 0, 0, 0]);
    }

    #[test]
    fn tap_each_zone() {
        for (c, z) in [(10, 0), (32, 1), (54, 2)] {
            let mut r = rec();
            hold_at(&mut r, 1000, 1090, c);
            assert_eq!(up(&mut r, 1100), [g(Tap, z)]);
            assert!(r.is_idle());
            assert!(up(&mut r, 1110).is_empty());
        }
    }

    #[test]
    fn tap_duration_limits() {
        let run = |end: u64| {
            let mut r = rec();
            hold_at(&mut r, 0, 40, 32);
            up(&mut r, end)
        };
        assert_eq!(run(250), [g(Tap, 1)]);
        assert!(run(251).is_empty());
        assert!(run(400).is_empty());
        assert!(run(499).is_empty());
    }

    #[test]
    fn hold_start_end() {
        let mut r = rec();
        hold_at(&mut r, 0, 490, 32);
        assert_eq!(down(&mut r, 500, 32), [g(HoldStart, 1)]);
        assert!(down(&mut r, 510, 32).is_empty());
        assert_eq!(up(&mut r, 600), [g(HoldEnd, 1)]);
        assert!(r.is_idle());
    }

    #[test]
    fn hold_survives_jitter() {
        let mut r = rec();
        let mut t = 0;
        let mut seen = Vec::new();
        while t <= 2000 {
            let c = 32 + if t % 20 == 0 { 2 } else { -2 };
            seen.extend(down(&mut r, t, c));
            t += 10;
        }
        assert_eq!(seen, [g(HoldStart, 1)]);
        assert_eq!(up(&mut r, 2010), [g(HoldEnd, 1)]);
    }

    #[test]
    fn hold_then_slide() {
        let mut r = rec();
        hold_at(&mut r, 0, 490, 32);
        assert_eq!(down(&mut r, 500, 32), [g(HoldStart, 1)]);
        assert_eq!(down(&mut r, 510, 50), [g(HoldEnd, 1), g(SlideForward, 2)]);
        assert!(up(&mut r, 520).is_empty());
    }

    #[test]
    fn slide_forward_in_order() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 10);
        assert!(down(&mut r, 40, 20).is_empty());
        assert_eq!(down(&mut r, 50, 30), [g(SlideForward, 1)]);
        assert!(down(&mut r, 60, 40).is_empty());
        assert_eq!(down(&mut r, 70, 50), [g(SlideForward, 2)]);
        assert!(down(&mut r, 1000, 50).is_empty());
        assert!(up(&mut r, 1010).is_empty());
    }

    #[test]
    fn slide_back() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 54);
        assert_eq!(down(&mut r, 40, 30), [g(SlideBack, 1)]);
        assert_eq!(down(&mut r, 50, 15), [g(SlideBack, 0)]);
        assert!(up(&mut r, 60).is_empty());
    }

    #[test]
    fn multi_zone_jump() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 5);
        assert_eq!(down(&mut r, 40, 60), [g(SlideForward, 1), g(SlideForward, 2)]);
        let mut r = ZoneRecognizer::new(ZoneConfig::even(6));
        hold_at(&mut r, 0, 30, 0);
        let all: Vec<_> = (1..6).map(|z| g(SlideForward, z)).collect();
        assert_eq!(down(&mut r, 40, 64), all);
        assert_eq!(r.update(50, Sample { touched: true, centroid: 0, two_finger: false }).len(), 5);
    }

    #[test]
    fn slide_inside_zone_suppresses_tap_and_hold() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 2);
        assert!(down(&mut r, 40, 9).is_empty());
        hold_at(&mut r, 50, 700, 9);
        assert!(up(&mut r, 710).is_empty());
        let mut r = rec();
        hold_at(&mut r, 0, 30, 2);
        assert!(down(&mut r, 40, 9).is_empty());
        assert!(up(&mut r, 100).is_empty());
    }

    #[test]
    fn boundary_rest_and_hysteresis() {
        // Resting on a boundary, wiggling one unit: no slide, no events.
        let mut r = rec();
        hold_at(&mut r, 0, 30, 21);
        for (i, c) in [20, 22, 20, 22, 21].iter().enumerate() {
            assert!(down(&mut r, 40 + 10 * i as u64, *c).is_empty());
        }
        // Inside a slide, oscillating within the hysteresis band is silent.
        let mut r = rec();
        hold_at(&mut r, 0, 30, 10);
        assert_eq!(down(&mut r, 40, 30), [g(SlideForward, 1)]);
        for i in 0..6 {
            let c = if i % 2 == 0 { 22 } else { 20 };
            assert!(down(&mut r, 50 + 10 * i, c).is_empty());
        }
        assert_eq!(down(&mut r, 200, 18), [g(SlideBack, 0)]);
        assert!(down(&mut r, 210, 22).is_empty());
        assert_eq!(down(&mut r, 220, 23), [g(SlideForward, 1)]);
        assert!(down(&mut r, 230, 23).is_empty());
    }

    #[test]
    fn settle_rough_first_sample() {
        let mut r = rec();
        for (t, c) in [(0, 5), (10, 20), (20, 35), (30, 40), (40, 40), (50, 40)] {
            assert!(down(&mut r, t, c).is_empty(), "t={t}");
        }
        assert_eq!(up(&mut r, 100), [g(Tap, 1)]);
    }

    #[test]
    fn lift_before_settle_taps() {
        let mut r = rec();
        hold_at(&mut r, 0, 10, 54);
        assert_eq!(up(&mut r, 20), [g(Tap, 2)]);
        let mut r = rec();
        assert!(down(&mut r, 0, 10).is_empty());
        assert!(down(&mut r, 10, 40).is_empty());
        assert_eq!(up(&mut r, 20), [g(Tap, 1)]);
    }

    #[test]
    fn reversed_swaps_zones_and_steps() {
        let cfg = ZoneConfig::even(3).reversed(true);
        let mut r = ZoneRecognizer::new(cfg);
        hold_at(&mut r, 0, 30, 10);
        assert_eq!(up(&mut r, 40), [g(Tap, 2)]);
        let mut r = ZoneRecognizer::new(cfg);
        hold_at(&mut r, 0, 30, 54);
        assert_eq!(down(&mut r, 40, 30), [g(SlideForward, 1)]);
        assert_eq!(down(&mut r, 50, 10), [g(SlideForward, 2)]);
        assert_eq!(down(&mut r, 60, 54), [g(SlideBack, 1), g(SlideBack, 0)]);
    }

    #[test]
    fn two_fingers_cancel_tap() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 32);
        assert!(two(&mut r, 40, 32).is_empty());
        assert!(!r.is_idle());
        assert!(up(&mut r, 50).is_empty());
        assert!(r.is_idle());
    }

    #[test]
    fn two_fingers_during_hold() {
        let mut r = rec();
        hold_at(&mut r, 0, 490, 32);
        assert_eq!(down(&mut r, 500, 32), [g(HoldStart, 1)]);
        assert_eq!(two(&mut r, 510, 32), [g(HoldEnd, 1)]);
        assert!(two(&mut r, 520, 32).is_empty());
        assert!(down(&mut r, 530, 10).is_empty());
        assert!(down(&mut r, 1500, 60).is_empty());
        assert!(up(&mut r, 1510).is_empty());
        assert!(r.is_idle());
        hold_at(&mut r, 2000, 2030, 32);
        assert_eq!(up(&mut r, 2040), [g(Tap, 1)]);
    }

    #[test]
    fn two_fingers_on_first_sample() {
        let mut r = rec();
        assert!(two(&mut r, 0, 32).is_empty());
        assert!(down(&mut r, 10, 32).is_empty());
        assert!(up(&mut r, 20).is_empty());
        hold_at(&mut r, 100, 130, 32);
        assert_eq!(up(&mut r, 140), [g(Tap, 1)]);
    }

    #[test]
    fn lost_cases() {
        let mut r = rec();
        hold_at(&mut r, 0, 490, 32);
        assert_eq!(down(&mut r, 500, 32), [g(HoldStart, 1)]);
        assert_eq!(r.lost().iter().collect::<Vec<_>>(), [g(HoldEnd, 1)]);
        assert!(r.is_idle());
        assert!(r.lost().is_empty());

        let mut r = rec();
        hold_at(&mut r, 0, 30, 32);
        assert!(r.lost().is_empty());
        assert!(up(&mut r, 40).is_empty());

        // Fresh touch after lost.
        hold_at(&mut r, 1000, 1030, 54);
        assert_eq!(up(&mut r, 1040), [g(Tap, 2)]);
    }

    #[test]
    fn one_zone() {
        let mut r = ZoneRecognizer::new(ZoneConfig::even(1));
        hold_at(&mut r, 0, 30, 5);
        assert_eq!(up(&mut r, 40), [g(Tap, 0)]);
        hold_at(&mut r, 100, 590, 5);
        assert_eq!(down(&mut r, 600, 5), [g(HoldStart, 0)]);
        assert_eq!(up(&mut r, 700), [g(HoldEnd, 0)]);
        hold_at(&mut r, 1000, 1030, 0);
        assert!(down(&mut r, 1040, 64).is_empty());
        assert!(down(&mut r, 1050, 0).is_empty());
        assert!(up(&mut r, 1060).is_empty());
    }

    #[test]
    fn centroid_clamped() {
        let mut r = rec();
        hold_at(&mut r, 0, 30, 500);
        assert_eq!(up(&mut r, 40), [g(Tap, 2)]);
        hold_at(&mut r, 100, 130, -500);
        assert_eq!(up(&mut r, 140), [g(Tap, 0)]);
        // Time going backwards does not panic.
        assert!(down(&mut r, 50, 0).is_empty());
    }

    #[test]
    fn position_table() {
        assert_eq!(position(0, g(Tap, 0)), (7, 0));
        assert_eq!(position(3, g(HoldStart, 5)), (10, 11));
        assert_eq!(position(3, g(HoldEnd, 5)), (10, 11));
        assert_eq!(position(2, g(SlideForward, 3)), (9, 12));
        assert_eq!(position(1, g(SlideBack, 1)), (8, 13));
        assert_eq!(position(99, g(Tap, 200)), (10, 5));
        assert_eq!(KEYMAP_ROWS, 11);
    }

    #[test]
    fn position_never_hits_matrix() {
        let kinds = [Tap, HoldStart, HoldEnd, SlideForward, SlideBack];
        for pad in 0..8 {
            for k in kinds {
                for zone in 0..=255u8 {
                    let (row, col) = position(pad, g(k, zone));
                    assert!((7..=10).contains(&row) && col <= 13, "{row},{col}");
                }
            }
        }
    }

    #[test]
    fn edge_mapping() {
        assert_eq!(edge(Tap), Edge::Pulse);
        assert_eq!(edge(SlideForward), Edge::Pulse);
        assert_eq!(edge(SlideBack), Edge::Pulse);
        assert_eq!(edge(HoldStart), Edge::Press);
        assert_eq!(edge(HoldEnd), Edge::Release);
        assert_eq!(SlideBack.name(), "slide_back");
        assert_eq!(HoldStart.name(), "hold_start");
    }
}
