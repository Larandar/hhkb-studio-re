//! Touch-strip zone gestures turned into key events.
//!
//! The touchpad task feeds each pad's samples to a `ZoneRecognizer` and hands
//! every resulting gesture to `post`. The injector (`run`) is a separate
//! future so its pulse delay never stalls pad polling: it publishes
//! `KeyboardEvent`s at the virtual keymap positions (rows 7 to 10, see
//! `hhkb_studio_re_proto::zones::position`), so layers and the keymap decide
//! what each gesture does.
//!
//! Taps and slide steps are pulses (press, `TAP_PULSE_MS`, release). A hold
//! presses on `HoldStart`. `HoldEnd` never travels through the channel: it sets
//! a bit in `PENDING_RELEASE`, so a full channel cannot leave a key stuck.
//! If the matching `HoldStart` was dropped, `SKIPPED_HOLD` makes the release
//! a no-op. If the release overtakes a queued `HoldStart`, the press is
//! swallowed instead.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use cortex_m::interrupt::Mutex;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::Timer;
use hhkb_studio_re_proto::touchpad::PAD_COUNT;
use hhkb_studio_re_proto::zones::{
    Edge, Gesture, GestureKind, MAX_ZONES, TAP_PULSE_MS, ZoneConfig, edge, position,
};
use rmk::event::{KeyboardEvent, publish_event_async};

/// Gestures kept for `AT+PADZONE`.
pub const LOG_LEN: usize = 16;

/// One recorded gesture, oldest entries are overwritten first.
#[derive(Clone, Copy)]
pub struct LogEntry {
    pub t_ms: u32,
    pub pad: u8,
    pub zone: u8,
    pub kind: GestureKind,
}

/// Gestures that could not be queued because the channel was full.
pub static DROPPED: AtomicU32 = AtomicU32::new(0);
/// Key events published by the injector (presses and releases).
pub static INJECTED: AtomicU32 = AtomicU32::new(0);

static QUEUE: Channel<CriticalSectionRawMutex, (u8, Gesture), 16> = Channel::new();
/// Wakes the injector when `PENDING_RELEASE` gains a bit.
static WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Holds to release, bit = pad * MAX_ZONES + zone.
static PENDING_RELEASE: AtomicU32 = AtomicU32::new(0);
/// Holds whose `HoldStart` was dropped: their `HoldEnd` is ignored.
static SKIPPED_HOLD: AtomicU32 = AtomicU32::new(0);

struct Log {
    entries: [Option<LogEntry>; LOG_LEN],
    /// Total written, the next slot is `count % LOG_LEN`.
    count: usize,
}

static LOG: Mutex<RefCell<Log>> = Mutex::new(RefCell::new(Log {
    entries: [None; LOG_LEN],
    count: 0,
}));

/// DEMO DEFAULTS, edit freely. Pad order S-L, F-L, F-R, S-R. The side pads
/// get six zones (wheel steps), the front pads three. Orientation (which end
/// is zone 0) is untested on hardware: flip `reversed` rather than the keymap.
pub fn demo_configs() -> [ZoneConfig; PAD_COUNT] {
    [
        ZoneConfig::even(6).reversed(false),
        ZoneConfig::even(3).reversed(false),
        ZoneConfig::even(3).reversed(false),
        ZoneConfig::even(6).reversed(false),
    ]
}

fn bit(pad: usize, zone: u8) -> u32 {
    1 << (pad.min(PAD_COUNT - 1) * MAX_ZONES + (zone as usize).min(MAX_ZONES - 1))
}

/// Record a gesture and queue it for the injector. Never blocks.
pub fn post(pad: usize, g: Gesture, now_ms: u64) {
    cortex_m::interrupt::free(|cs| {
        let mut log = LOG.borrow(cs).borrow_mut();
        let slot = log.count % LOG_LEN;
        log.entries[slot] = Some(LogEntry {
            t_ms: now_ms as u32,
            pad: pad as u8,
            zone: g.zone,
            kind: g.kind,
        });
        log.count = log.count.wrapping_add(1);
    });
    match g.kind {
        GestureKind::HoldEnd => {
            let b = bit(pad, g.zone);
            if SKIPPED_HOLD.fetch_and(!b, Relaxed) & b == 0 {
                PENDING_RELEASE.fetch_or(b, Relaxed);
                WAKE.signal(());
            }
        }
        // A new hold of a zone whose previous release has not been injected
        // yet (the injector is stalled): drop it, or the two releases would
        // merge into one bit and the second press could stay down.
        GestureKind::HoldStart if PENDING_RELEASE.load(Relaxed) & bit(pad, g.zone) != 0 => {
            DROPPED.fetch_add(1, Relaxed);
            SKIPPED_HOLD.fetch_or(bit(pad, g.zone), Relaxed);
        }
        kind => {
            if QUEUE.try_send((pad as u8, g)).is_err() {
                DROPPED.fetch_add(1, Relaxed);
                if kind == GestureKind::HoldStart {
                    SKIPPED_HOLD.fetch_or(bit(pad, g.zone), Relaxed);
                }
            }
        }
    }
}

/// Logged gestures, oldest first; unwritten entries are `None`.
pub fn log_snapshot() -> [Option<LogEntry>; LOG_LEN] {
    cortex_m::interrupt::free(|cs| {
        let log = LOG.borrow(cs).borrow();
        let mut out = [None; LOG_LEN];
        let n = log.count.min(LOG_LEN);
        let start = log.count - n;
        for (i, o) in out.iter_mut().enumerate().take(n) {
            *o = log.entries[(start + i) % LOG_LEN];
        }
        out
    })
}

async fn send(pad: u8, g: Gesture, pressed: bool) {
    let (row, col) = position(pad as usize, g);
    publish_event_async(KeyboardEvent::key(row, col, pressed)).await;
    INJECTED.fetch_add(1, Relaxed);
}

/// Release every held key whose release is pending.
async fn release_pending(held: &mut u32) {
    let due = PENDING_RELEASE.load(Relaxed) & *held;
    for b in 0..(PAD_COUNT * MAX_ZONES) {
        if due & (1 << b) != 0 {
            let g = Gesture {
                kind: GestureKind::HoldStart,
                zone: (b % MAX_ZONES) as u8,
            };
            send((b / MAX_ZONES) as u8, g, false).await;
            *held &= !(1 << b);
            PENDING_RELEASE.fetch_and(!(1 << b), Relaxed);
        }
    }
}

/// The injector task. Join it next to the other tasks; it never returns.
pub async fn run() -> ! {
    let mut held: u32 = 0;
    loop {
        release_pending(&mut held).await;
        match select(QUEUE.receive(), WAKE.wait()).await {
            Either::First((pad, g)) => match edge(g.kind) {
                Edge::Pulse => {
                    send(pad, g, true).await;
                    Timer::after_millis(TAP_PULSE_MS).await;
                    send(pad, g, false).await;
                }
                Edge::Press => {
                    let b = bit(pad as usize, g.zone);
                    // Its release already arrived: swallow the press.
                    if PENDING_RELEASE.fetch_and(!b, Relaxed) & b == 0 {
                        send(pad, g, true).await;
                        held |= b;
                    }
                }
                Edge::Release => {}
            },
            Either::Second(()) => {}
        }
    }
}
