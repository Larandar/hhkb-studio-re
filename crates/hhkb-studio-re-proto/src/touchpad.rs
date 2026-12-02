//! Stock CY8C4014 gesture-pad live frame (`0x11..0x1D`) and the wake-then-poll
//! state machine RMK drives over it. Hardware-free: the RMK task does the I2C
//! reads, the `EXTI` waits and the USB writes. Register map, frame hazards and
//! the polling rationale: `docs/touchpad-protocol.md`.
//!
//! Per pad, the machine is `Idle` (no I2C traffic) or `Active` (polled every
//! [`POLL_PERIOD_MS`]). An `INT` edge makes a pad `Active`. It returns to
//! `Idle` once it has reported not-touched for [`RELEASE_GRACE_MS`], or after
//! [`LOST_AFTER_FAILS`] consecutive failed or invalid reads (the caller then
//! forces a Note Off). `INT` is a gesture-event pulse, not a per-frame pulse,
//! so a held finger is tracked by polling, and a release is always seen in a
//! polled frame rather than inferred from `INT`.

/// 7-bit EZI2C addresses in pad order: S-L (`PB2`), F-L (`PB3`), F-R (`PB1`), S-R (`PB0`).
pub const PAD_ADDRS: [u8; 4] = [0x08, 0x09, 0x0a, 0x0b];
pub const PAD_COUNT: usize = PAD_ADDRS.len();

/// Start of the live CapSense + gesture block (`0x11..0x1D`, 13 bytes).
pub const REG_LIVE: u8 = 0x11;
pub const FRAME_LEN: usize = 13;

/// Default stock output scale (`reg 0x01..0x02 = 0x0040`). RMK never writes it.
pub const DEFAULT_SCALE: i16 = 64;
/// Widest pad has 13 electrodes, so the raw mask never sets bits 13..15.
const ELECTRODE_MASK_LIMIT: u16 = 1 << 13;
/// Event IDs the pad firmware writes to `0x17`, plus `0x00` for a buffer no
/// event has been published to yet (the boot value is not documented).
const EVENT_IDS: [u8; 6] = [0x00, 0x05, 0x06, 0x07, 0x09, 0x0B];

/// MIDI Channel 1 (0-indexed 0) CC numbers for S-L, F-L, F-R, S-R.
pub const MIDI_CC_BASE: u8 = 16;
/// MIDI Channel 1 Note numbers for S-L, F-L, F-R, S-R touch gate (C4..D#4).
pub const MIDI_NOTE_BASE: u8 = 60;

/// Poll period of an active pad. 100 Hz is about three times the measured
/// event-pulse rate (31-35 Hz), so the centroid is never staler than one pad
/// event, while a pass over all four pads (4 x ~0.4 ms at 400 kHz) still
/// leaves the bus idle over 80 % of the time. The pad's real scan rate is
/// unknown; this is a starting value, to be measured.
pub const POLL_PERIOD_MS: u64 = 10;
/// How long a pad must keep reporting not-touched before it stops being
/// polled. Long enough to catch a lift-and-retouch that raises no `INT`, and
/// well inside the pad's ~1 s awake window after lift, so every grace poll
/// meets an awake pad rather than the NACK/TIMEOUT pattern of a sleeping one.
pub const RELEASE_GRACE_MS: u64 = 200;
/// Consecutive failed or invalid reads before a pad counts as lost: about
/// 50 ms at [`POLL_PERIOD_MS`]. Rides through a torn frame or a single bus
/// glitch; a pad that went to sleep (alternating NACK/TIMEOUT, or repeating a
/// misaligned frame) is dropped, and its note forced off, within ~100 ms.
pub const LOST_AFTER_FAILS: u8 = 5;

/// Why a 13-byte read from `0x11` was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// The first byte echoes the register address: the frame is shifted.
    Misaligned,
    /// The read ended early: the reserved byte `0x19` is not `0x00`, as it is
    /// when the tail is padded with `0xFF`.
    Truncated,
    /// Reserved bits are set in `0x11`, or `0x17` holds an unknown value. The
    /// direction at `0x18` is not checked: it is `reg 0x03 + 1` or `+ 2`, and
    /// the host can write `reg 0x03`.
    Reserved,
    /// Electrode mask or centroid out of range.
    OutOfRange,
    /// Touch flag, electrode count and electrode mask disagree.
    Inconsistent,
}

/// Parsed 13-byte EZI2C frame from registers `0x11..0x1D`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadFrame {
    /// `0x11`: CapSense widget active bitmask (bits `0..2`; bit 0 = finger down).
    pub widget_active: u8,
    /// `0x12`: Active electrode count.
    pub active_electrodes: u8,
    /// `0x13..0x14`: Raw active electrode bitmask (10-13 bits; disjoint runs
    /// indicate two-finger touches).
    pub electrode_mask: u16,
    /// `0x15..0x16`: Live scaled centroid position (`0..64` at default scale).
    pub centroid: i16,
    /// `0x17`: Event / gesture ID (`0x05` swipe start, `0x06` drag, `0x07` release,
    /// `0x09` touch down, `0x0B` tap/release).
    pub event_id: u8,
    /// `0x18`: Direction (`0x03` or `0x04`).
    pub direction: u8,
    /// `0x1A..0x1B`: Scaled event position.
    pub event_pos: i16,
    /// `0x1C..0x1D`: Scaled event delta.
    pub event_delta: i16,
}

impl PadFrame {
    /// Parse and validate a 13-byte read from register `0x11`.
    ///
    /// Every field that reaches MIDI (`0x11..0x16`) is checked. A truncated
    /// read is padded with `0xFF` from the cut onward, so a cut at or before
    /// `0x19` breaks the zero reserved byte there. A cut after it only touches
    /// the event position and delta, which no MIDI message uses.
    pub fn parse(buf: &[u8; FRAME_LEN]) -> Result<Self, FrameError> {
        if buf[0] == REG_LIVE {
            return Err(FrameError::Misaligned);
        }
        if buf[8] != 0 {
            return Err(FrameError::Truncated);
        }
        let frame = Self {
            widget_active: buf[0],
            active_electrodes: buf[1],
            electrode_mask: u16::from_le_bytes([buf[2], buf[3]]),
            centroid: i16::from_le_bytes([buf[4], buf[5]]),
            event_id: buf[6],
            direction: buf[7],
            event_pos: i16::from_le_bytes([buf[9], buf[10]]),
            event_delta: i16::from_le_bytes([buf[11], buf[12]]),
        };
        if frame.widget_active & !0x07 != 0
            || !EVENT_IDS.contains(&frame.event_id)
        {
            return Err(FrameError::Reserved);
        }
        if frame.electrode_mask >= ELECTRODE_MASK_LIMIT
            || !(0..=DEFAULT_SCALE).contains(&frame.centroid)
        {
            return Err(FrameError::OutOfRange);
        }
        if u32::from(frame.active_electrodes) != frame.electrode_mask.count_ones()
            || frame.is_touched() != (frame.active_electrodes != 0)
        {
            return Err(FrameError::Inconsistent);
        }
        Ok(frame)
    }

    /// True when at least one finger is currently detected on the pad.
    pub fn is_touched(&self) -> bool {
        (self.widget_active & 0x01) != 0
    }

    /// Scale the live centroid (`0..64` under default stock scale) to MIDI `0..127`.
    pub fn centroid_midi(&self) -> u8 {
        let clamped = self.centroid.clamp(0, DEFAULT_SCALE) as u16;
        ((clamped * 127) / (DEFAULT_SCALE as u16)) as u8
    }

    /// True when `electrode_mask` contains two or more disjoint bit runs
    /// (e.g. simultaneous top+bottom two-finger touch).
    pub fn is_two_finger(&self) -> bool {
        let m = self.electrode_mask;
        if m == 0 {
            return false;
        }
        let shifted = m >> m.trailing_zeros();
        (shifted & shifted.wrapping_add(1)) != 0
    }
}

/// Up to two USB-MIDI event packets (Note On/Off and CC) for one pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MidiPackets {
    buf: [u8; 8],
    len: usize,
}

impl MidiPackets {
    fn push(&mut self, pkt: [u8; 4]) {
        self.buf[self.len..self.len + 4].copy_from_slice(&pkt);
        self.len += 4;
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

fn note_on(pad: usize) -> [u8; 4] {
    // Cable 0, CIN 0x09 (Note On), Ch 1, velocity 127
    [0x09, 0x90, MIDI_NOTE_BASE + pad as u8, 127]
}

fn note_off(pad: usize) -> [u8; 4] {
    // Cable 0, CIN 0x08 (Note Off), Ch 1, velocity 0
    [0x08, 0x80, MIDI_NOTE_BASE + pad as u8, 0]
}

/// What the host was last sent for one pad. The caller replaces it with the
/// `next` state returned alongside packets only once the host accepted them,
/// so it always reflects what the host actually holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PadMidiState {
    pub touched: bool,
    pub last_cc: Option<u8>,
}

impl PadMidiState {
    /// Packets that bring the host from `self` to `frame`: a Note On/Off on a
    /// touch change and a CC when the touched centroid moved.
    pub fn update(&self, pad: usize, frame: &PadFrame) -> (MidiPackets, Self) {
        let mut pkts = MidiPackets::default();
        let mut next = *self;
        let touched = frame.is_touched();
        if touched != next.touched {
            next.touched = touched;
            pkts.push(if touched { note_on(pad) } else { note_off(pad) });
        }
        if touched {
            let cc_val = frame.centroid_midi();
            if next.last_cc != Some(cc_val) {
                next.last_cc = Some(cc_val);
                // Cable 0, CIN 0x0B (Control Change), Ch 1
                pkts.push([0x0B, 0xB0, MIDI_CC_BASE + pad as u8, cc_val & 0x7F]);
            }
        }
        (pkts, next)
    }

    /// A forced Note Off when the host still holds the gate, so a pad that
    /// goes away never leaves a stuck note. Empty when nothing is held.
    pub fn release(&self, pad: usize) -> (MidiPackets, Self) {
        let mut pkts = MidiPackets::default();
        if self.touched {
            pkts.push(note_off(pad));
        }
        (pkts, Self::default())
    }
}

/// Poll state of one pad.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PadPoll {
    /// Not polled; only an `INT` edge (or a re-attach) makes it active.
    #[default]
    Idle,
    /// Polled every [`POLL_PERIOD_MS`].
    Active {
        /// Time of the first not-touched frame in the current untouched run.
        untouched_since: Option<u64>,
        /// Consecutive failed or invalid reads.
        fails: u8,
    },
}

/// What the caller does with one polled read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Valid frame: send its MIDI update, keep polling.
    Emit(PadFrame),
    /// Valid not-touched frame and the grace has run out: send its MIDI
    /// update, then force-release (in case the Note Off never reached the
    /// host) and stop polling.
    EmitAndIdle(PadFrame),
    /// Failed or invalid read: no MIDI, keep polling.
    Retry,
    /// [`LOST_AFTER_FAILS`] bad reads in a row: force-release, stop polling.
    Lost,
}

impl PadPoll {
    /// An `INT` edge (or re-attach): start polling. A pad already active keeps
    /// its grace and failure counters, so `INT` noise cannot keep a pad that
    /// reports not-touched polled forever.
    pub fn wake(&mut self) {
        if *self == Self::Idle {
            *self = Self::Active {
                untouched_since: None,
                fails: 0,
            };
        }
    }

    pub fn is_active(&self) -> bool {
        *self != Self::Idle
    }

    /// Feed one read taken at `now_ms` (`None` = I2C error, timeout or a frame
    /// [`PadFrame::parse`] rejected).
    pub fn on_read(&mut self, read: Option<PadFrame>, now_ms: u64) -> Step {
        let Self::Active {
            untouched_since,
            fails,
        } = self
        else {
            return Step::Retry;
        };
        match read {
            None => {
                *fails += 1;
                if *fails >= LOST_AFTER_FAILS {
                    *self = Self::Idle;
                    return Step::Lost;
                }
                Step::Retry
            }
            Some(frame) => {
                *fails = 0;
                if frame.is_touched() {
                    *untouched_since = None;
                    return Step::Emit(frame);
                }
                let since = *untouched_since.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= RELEASE_GRACE_MS {
                    *self = Self::Idle;
                    return Step::EmitAndIdle(frame);
                }
                Step::Emit(frame)
            }
        }
    }
}

/// Poll state of all four pads. The task is idle (waits on `INT` only, no I2C
/// traffic) exactly when no pad is active.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PadSession {
    pub pads: [PadPoll; PAD_COUNT],
}

impl PadSession {
    /// Stop polling every pad, e.g. on detach.
    pub fn stop_all(&mut self) {
        self.pads = [PadPoll::Idle; PAD_COUNT];
    }

    pub fn any_active(&self) -> bool {
        self.pads.iter().any(PadPoll::is_active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: [u8; FRAME_LEN] = [0x00, 0, 0, 0, 0, 0, 0x09, 0, 0, 0, 0, 0, 0];
    // From sr-0b-live.yml.
    const TOUCH: [u8; FRAME_LEN] = [
        0x01, 0x02, 0x18, 0x00, 0x12, 0x00, 0x06, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00,
    ];
    const TWO_FINGER: [u8; FRAME_LEN] = [
        0x01, 0x04, 0x86, 0x01, 0x07, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const RELEASE: [u8; FRAME_LEN] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x04, 0x00, 0x00, 0x31, 0x00, 0x00,
    ];
    const MISALIGNED: [u8; FRAME_LEN] = [
        0x11, 0x07, 0x04, 0x00, 0x31, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    ];

    fn frame(buf: &[u8; FRAME_LEN]) -> PadFrame {
        PadFrame::parse(buf).unwrap()
    }

    /// `TOUCH` cut after `keep` bytes, the rest `0xFF` with a partial byte at
    /// the cut, as in the truncated reads in sr-0b.yml.
    fn truncated(keep: usize, partial: u8) -> [u8; FRAME_LEN] {
        let mut b = TOUCH;
        b[keep] = partial;
        for x in &mut b[keep + 1..] {
            *x = 0xff;
        }
        b
    }

    #[test]
    fn parses_captured_frames() {
        let f = frame(&TOUCH);
        assert!(f.is_touched());
        assert_eq!((f.electrode_mask, f.centroid), (0x0018, 18));
        assert!(frame(&TWO_FINGER).is_two_finger());
        assert!(!frame(&RELEASE).is_touched());
        assert!(!frame(&IDLE).is_touched());
    }

    /// Every frame of the live capture parses, except the misaligned ones.
    #[test]
    fn validates_the_whole_live_capture() {
        let yml = include_str!("../../../captures/touchpads/sr-0b-live.yml");
        let (mut ok, mut misaligned) = (0, 0);
        for line in yml.lines().filter_map(|l| l.trim().strip_prefix("data: ")) {
            let hex = line.trim_matches('"');
            let mut b = [0u8; FRAME_LEN];
            for (i, x) in b.iter_mut().enumerate() {
                *x = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
            }
            match PadFrame::parse(&b) {
                Ok(_) => ok += 1,
                Err(FrameError::Misaligned) => misaligned += 1,
                Err(e) => panic!("{hex}: {e:?}"),
            }
        }
        assert_eq!((ok, misaligned), (83, 12));
    }

    #[test]
    fn rejects_misaligned_frame() {
        assert_eq!(PadFrame::parse(&MISALIGNED), Err(FrameError::Misaligned));
    }

    #[test]
    fn rejects_truncated_frames_with_a_valid_first_byte() {
        for keep in 1..=8 {
            for partial in [0x0f, 0x3f, 0x7f, 0xff] {
                let b = truncated(keep, partial);
                assert_eq!(b[0], 0x01);
                assert!(PadFrame::parse(&b).is_err(), "keep={keep} partial={partial:#x}");
            }
        }
        let mut b = IDLE;
        b[1..].fill(0xff);
        assert_eq!(PadFrame::parse(&b), Err(FrameError::Truncated));
    }

    #[test]
    fn rejects_inconsistent_and_out_of_range_frames() {
        let mut b = TOUCH;
        b[1] = 3; // count vs mask
        assert_eq!(PadFrame::parse(&b), Err(FrameError::Inconsistent));
        let mut b = IDLE;
        b[1] = 1; // count without touch
        b[2] = 1;
        assert_eq!(PadFrame::parse(&b), Err(FrameError::Inconsistent));
        let mut b = TOUCH;
        b[4] = 65;
        assert_eq!(PadFrame::parse(&b), Err(FrameError::OutOfRange));
        let mut b = TOUCH;
        b[0] = 0x09;
        assert_eq!(PadFrame::parse(&b), Err(FrameError::Reserved));
        let mut b = TOUCH;
        b[6] = 0x08;
        assert_eq!(PadFrame::parse(&b), Err(FrameError::Reserved));
        // Any direction parses: it follows the host-writable `reg 0x03`.
        for d in [0x00, 0x01, 0x02, 0x04, 0xFF] {
            let mut b = TOUCH;
            b[7] = d;
            assert!(PadFrame::parse(&b).is_ok());
        }
    }

    /// The RMK loop, minus hardware: polls every active pad each period and
    /// applies its steps, with a host that accepts every write.
    struct Sim {
        session: PadSession,
        midi: [PadMidiState; PAD_COUNT],
        now: u64,
        sent: Vec<[u8; 4]>,
    }

    impl Sim {
        fn new() -> Self {
            Self {
                session: PadSession::default(),
                midi: [PadMidiState::default(); PAD_COUNT],
                now: 0,
                sent: Vec::new(),
            }
        }

        fn send(&mut self, pad: usize, (pkts, next): (MidiPackets, PadMidiState)) {
            for p in pkts.as_bytes().chunks(4) {
                self.sent.push(p.try_into().unwrap());
            }
            self.midi[pad] = next;
        }

        /// One poll pass at the current time; `read` answers pad 3 (S-R).
        fn poll(&mut self, read: Option<[u8; FRAME_LEN]>) {
            let pad = 3;
            if !self.session.pads[pad].is_active() {
                return;
            }
            let read = read.and_then(|b| PadFrame::parse(&b).ok());
            match self.session.pads[pad].on_read(read, self.now) {
                Step::Emit(f) => self.send(pad, self.midi[pad].update(pad, &f)),
                Step::EmitAndIdle(f) => {
                    self.send(pad, self.midi[pad].update(pad, &f));
                    self.send(pad, self.midi[pad].release(pad));
                }
                Step::Retry => {}
                Step::Lost => self.send(pad, self.midi[pad].release(pad)),
            }
            self.now += POLL_PERIOD_MS;
        }

        fn detach(&mut self) {
            self.session.stop_all();
            for pad in 0..PAD_COUNT {
                self.send(pad, self.midi[pad].release(pad));
            }
        }

        fn note_offs(&self) -> usize {
            self.sent.iter().filter(|p| p[0] == 0x08).count()
        }
    }

    #[test]
    fn hold_without_int_keeps_note_and_sees_release() {
        let mut sim = Sim::new();
        sim.session.pads[3].wake(); // the only INT
        for _ in 0..300 {
            sim.poll(Some(TOUCH)); // 3 s still finger, no further INT
        }
        assert!(sim.session.any_active());
        assert_eq!(sim.sent, [[0x09, 0x90, 63, 127], [0x0B, 0xB0, 19, 35]]);
        sim.poll(Some(RELEASE));
        assert_eq!(sim.sent.last(), Some(&[0x08, 0x80, 63, 0]));
        for _ in 0..RELEASE_GRACE_MS / POLL_PERIOD_MS + 1 {
            sim.poll(Some(RELEASE));
        }
        assert!(!sim.session.any_active());
        assert_eq!(sim.note_offs(), 1);
    }

    #[test]
    fn retouch_inside_grace_is_seen_without_int() {
        let mut sim = Sim::new();
        sim.session.pads[3].wake();
        sim.poll(Some(TOUCH));
        sim.poll(Some(RELEASE));
        sim.poll(Some(TOUCH));
        assert_eq!(sim.sent.iter().filter(|p| p[0] == 0x09).count(), 2);
        assert!(sim.session.any_active());
    }

    #[test]
    fn spurious_wake_goes_idle_silently() {
        let mut sim = Sim::new();
        sim.session.pads[3].wake();
        let mut polls = 0;
        while sim.session.any_active() {
            sim.poll(Some(IDLE));
            polls += 1;
            // INT noise while untouched must not extend the grace.
            if sim.session.pads[3].is_active() {
                sim.session.pads[3].wake();
            }
        }
        assert!(sim.sent.is_empty());
        assert_eq!(polls as u64, RELEASE_GRACE_MS / POLL_PERIOD_MS + 1);
    }

    #[test]
    fn invalid_frames_never_reach_midi_and_lost_pad_releases() {
        let mut sim = Sim::new();
        sim.session.pads[3].wake();
        sim.poll(Some(TOUCH));
        for _ in 0..LOST_AFTER_FAILS - 1 {
            sim.poll(Some(MISALIGNED));
            sim.poll(Some(truncated(4, 0x3f)));
            sim.poll(None);
            sim.poll(Some(TOUCH)); // a good frame resets the count
        }
        assert_eq!(sim.sent.len(), 2);
        for _ in 0..LOST_AFTER_FAILS {
            sim.poll(Some(MISALIGNED));
        }
        assert!(!sim.session.any_active());
        assert_eq!(sim.sent.last(), Some(&[0x08, 0x80, 63, 0]));
        assert_eq!(sim.note_offs(), 1);
    }

    #[test]
    fn lease_mid_touch_yields_exactly_one_note_off() {
        let mut sim = Sim::new();
        sim.session.pads[3].wake();
        sim.poll(Some(TOUCH));
        sim.detach();
        assert_eq!(sim.sent.last(), Some(&[0x08, 0x80, 63, 0]));
        // Re-attach after the finger lifted: no `INT` is low, so no pad is
        // woken. Sleeping pads are never read (reading them jammed the bus on
        // hardware), and the detach has already sent the one Note Off.
        assert!(!sim.session.any_active());
        assert_eq!(sim.note_offs(), 1);
    }
}
