//! Async hardware I2C1 + EXTI driver for the four CY8C4014LQI-422 rim gesture
//! touchpads, exposing live touch state and centroids over USB MIDI.
//!
//! See `docs/touchpad-protocol.md` and `docs/i2c-lease.md`. Frame parsing and
//! the poll state machine live in `hhkb_studio_re_proto::touchpad`.
//!
//! - Wake-then-poll: idle means no I2C traffic, the task sleeps on the
//!   `PB0..PB3` `EXTI` falling edges (and on an `AT+I2CLEASE` request). An
//!   edge makes that pad active; active pads are polled every
//!   `POLL_PERIOD_MS` until they have reported not-touched for
//!   `RELEASE_GRACE_MS`. `INT` is a gesture-event pulse, not a per-frame
//!   one, so a held finger and its release are seen by polling.
//! - Read-only EZI2C access: reads 13 bytes from `0x11` (`0x11..0x1D`) via
//!   repeated-START `write_read`, rejects misaligned and truncated frames
//!   (`PadFrame::parse`), and never writes `0xAA` to reg `0x04`.
//! - Zone gestures: every valid frame also feeds a per-pad `ZoneRecognizer`;
//!   its gestures go to `zonekeys::post` (never blocks MIDI). Every forced
//!   Note Off also calls `lost()`, so no zone key stays held.
//! - Cooperative bus lease: drops `I2c` (tri-stating `PB8`/`PB9` to Hi-Z) and
//!   acknowledges detach before `AT+I2CLEASE` replies `OK`, then re-initializes
//!   `I2C1` once the lease expires or is released.

use core::sync::atomic::Ordering;

use embassy_futures::select::{Either3, Either4, select3, select4};
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::i2c::{self, I2c};
use embassy_stm32::mode::Async;
use embassy_stm32::time::Hertz;
use embassy_stm32::usb::Driver;
use embassy_stm32::{Peri, peripherals};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_usb::class::midi::Sender as MidiSender;
use hhkb_studio_re_board::lease;
use hhkb_studio_re_proto::touchpad::{
    FRAME_LEN, MidiPackets, PAD_ADDRS, PAD_COUNT, POLL_PERIOD_MS, PadFrame, PadMidiState,
    PadSession, REG_LIVE, Step,
};
use hhkb_studio_re_proto::zones::{Sample, ZoneRecognizer};

use crate::{Irqs, zonekeys};

/// Hard upper bound on a single 13-byte I2C transfer at 400 kHz (~0.35 ms
/// nominal). A pad is only read when it should be awake, but an `INT`
/// glitch can address a sleeping one, which holds `SCL` until its next wake
/// (up to about 470 ms). Cutting that off can jam the bus until power is
/// removed, so the bound sits above the longest stretch.
const I2C_OP_TIMEOUT: Duration = Duration::from_millis(700);
/// The peripheral's own timeout: below [`I2C_OP_TIMEOUT`], so a stuck
/// transfer ends inside the driver and not by dropping its future.
const I2C_BUS_TIMEOUT: Duration = Duration::from_millis(650);
/// Hard upper bound on a USB MIDI IN write so an unread host endpoint never
/// stalls touchpad reads, lease detach, or the failsafe watchdog.
const MIDI_TX_TIMEOUT: Duration = Duration::from_millis(5);
/// After a MIDI write timed out, how long to skip further writes.
const MIDI_STALL_BACKOFF_MS: u32 = 250;

type Midi = MidiSender<'static, Driver<'static, peripherals::USB>>;

/// Hardware resources owned by the touchpad task.
pub struct TouchpadHardware {
    pub i2c1: Peri<'static, peripherals::I2C1>,
    pub scl: Peri<'static, peripherals::PB8>,
    pub sda: Peri<'static, peripherals::PB9>,
    pub tx_dma: Peri<'static, peripherals::DMA2_CH7>,
    pub rx_dma: Peri<'static, peripherals::DMA2_CH6>,
    /// Pad 0: Side Left (`S-L`, `0x08`, `PB2`).
    pub int_sl: ExtiInput<'static, Async>,
    /// Pad 1: Front Left (`F-L`, `0x09`, `PB3`).
    pub int_fl: ExtiInput<'static, Async>,
    /// Pad 2: Front Right (`F-R`, `0x0a`, `PB1`).
    pub int_fr: ExtiInput<'static, Async>,
    /// Pad 3: Side Right (`S-R`, `0x0b`, `PB0`).
    pub int_sr: ExtiInput<'static, Async>,
}

/// The four `INT` lines in pad order.
struct IntLines<'a>([&'a mut ExtiInput<'static, Async>; PAD_COUNT]);

impl IntLines<'_> {
    /// Wait for the next `INT` falling edge; returns the pad index.
    async fn wait(&mut self) -> usize {
        let [sl, fl, fr, sr] = &mut self.0;
        match select4(
            sl.wait_for_falling_edge(),
            fl.wait_for_falling_edge(),
            fr.wait_for_falling_edge(),
            sr.wait_for_falling_edge(),
        )
        .await
        {
            Either4::First(()) => 0,
            Either4::Second(()) => 1,
            Either4::Third(()) => 2,
            Either4::Fourth(()) => 3,
        }
    }

    /// Wake every pad whose `INT` is low now: its edge may have fallen while
    /// no wait was armed (during a poll pass).
    ///
    /// A pad that was just dropped as lost is not re-armed by level: its
    /// `INT` may be stuck or floating low (a pad left in its bootloader holds
    /// it low), and it would be read forever. `lost` is cleared once the
    /// line is seen high again, so the next real edge counts.
    fn wake_low(&self, session: &mut PadSession, lost: &mut [bool; PAD_COUNT]) {
        for ((line, pad), lost) in self.0.iter().zip(&mut session.pads).zip(lost) {
            match (line.is_low(), *lost) {
                (true, false) => pad.wake(),
                (false, true) => *lost = false,
                _ => {}
            }
        }
    }
}

fn i2c_config() -> i2c::Config {
    let mut cfg = i2c::Config::default();
    cfg.frequency = Hertz::khz(400);
    // Board has external pull-ups on PB8/PB9.
    cfg.sda_pullup = false;
    cfg.scl_pullup = false;
    cfg.timeout = I2C_BUS_TIMEOUT;
    cfg
}

/// Diagnostic counters for `AT+PADSTAT`.
pub mod stat {
    use core::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};

    use super::{FRAME_LEN, PAD_COUNT};

    pub static WAKES: [AtomicU32; PAD_COUNT] = [const { AtomicU32::new(0) }; PAD_COUNT];
    pub static READ_OK: AtomicU32 = AtomicU32::new(0);
    pub static I2C_ERR: AtomicU32 = AtomicU32::new(0);
    pub static I2C_TIMEOUT: AtomicU32 = AtomicU32::new(0);
    /// Indexed by `FrameError as usize`.
    pub static PARSE_ERR: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
    pub static LOST: AtomicU32 = AtomicU32::new(0);
    /// 1 while the pad task owns `I2C1`, 0 while detached for a lease.
    pub static ATTACHED: AtomicU32 = AtomicU32::new(0);
    /// Times the pad task detached for a lease and re-attached.
    pub static DETACHES: AtomicU32 = AtomicU32::new(0);
    /// Zone gestures produced by the recognisers and handed to `zonekeys`.
    pub static ZONE_EVENTS: AtomicU32 = AtomicU32::new(0);
    pub static MIDI_OK: AtomicU32 = AtomicU32::new(0);
    pub static MIDI_FAIL: AtomicU32 = AtomicU32::new(0);
    /// Non-zero while MIDI writes are being skipped after a timeout.
    pub static MIDI_STALLED: AtomicU32 = AtomicU32::new(0);
    /// `Instant` in ms (truncated) of the last MIDI write timeout.
    pub static MIDI_STALLED_AT: AtomicU32 = AtomicU32::new(0);
    /// Last `i2c::Error` seen, as a small code (0 = none yet).
    pub static LAST_I2C: AtomicU8 = AtomicU8::new(0);
    /// Last frame that failed validation.
    pub static LAST_BAD: [AtomicU8; FRAME_LEN] = [const { AtomicU8::new(0) }; FRAME_LEN];
    /// Last frame that passed validation.
    pub static LAST_GOOD: [AtomicU8; FRAME_LEN] = [const { AtomicU8::new(0) }; FRAME_LEN];

    pub fn bump(c: &AtomicU32) {
        c.fetch_add(1, Relaxed);
    }
    pub fn get(c: &AtomicU32) -> u32 {
        c.load(Relaxed)
    }
    pub fn store(dst: &[AtomicU8; FRAME_LEN], src: &[u8; FRAME_LEN]) {
        for (d, s) in dst.iter().zip(src) {
            d.store(*s, Relaxed);
        }
    }
    pub fn load(src: &[AtomicU8; FRAME_LEN]) -> [u8; FRAME_LEN] {
        core::array::from_fn(|i| src[i].load(Relaxed))
    }
}

fn i2c_error_code(e: &i2c::Error) -> u8 {
    match e {
        i2c::Error::Bus => 1,
        i2c::Error::Arbitration => 2,
        i2c::Error::Nack => 3,
        i2c::Error::Timeout => 4,
        i2c::Error::Crc => 5,
        i2c::Error::Overrun => 6,
        i2c::Error::ZeroLengthTransfer => 7,
        #[allow(unreachable_patterns)]
        _ => 9,
    }
}

/// One live-block read. `None` on NACK, timeout, or a frame that fails
/// validation, so a bad frame never reaches MIDI.
async fn read_pad(i2c: &mut I2c<'_, Async, i2c::Master>, addr: u8) -> Option<PadFrame> {
    let mut buf = [0u8; FRAME_LEN];
    match with_timeout(I2C_OP_TIMEOUT, i2c.write_read(addr, &[REG_LIVE], &mut buf)).await {
        Ok(Ok(())) => match PadFrame::parse(&buf) {
            Ok(frame) => {
                stat::bump(&stat::READ_OK);
                stat::store(&stat::LAST_GOOD, &buf);
                Some(frame)
            }
            Err(e) => {
                stat::bump(&stat::PARSE_ERR[e as usize]);
                stat::store(&stat::LAST_BAD, &buf);
                None
            }
        },
        Ok(Err(e)) => {
            stat::bump(&stat::I2C_ERR);
            stat::LAST_I2C.store(i2c_error_code(&e), core::sync::atomic::Ordering::Relaxed);
            None
        }
        Err(_) => {
            stat::bump(&stat::I2C_TIMEOUT);
            None
        }
    }
}

/// Send `pkts` and commit `next` only when the endpoint accepted them.
/// Returns false when the write failed or timed out. Accepted is not the same
/// as read: with no MIDI client the first packet stays queued on the endpoint,
/// so a client that opens the port later may read one stale Note On, followed
/// by its Note Off.
async fn send(
    midi_tx: &mut Midi,
    (pkts, next): (MidiPackets, PadMidiState),
    state: &mut PadMidiState,
) -> bool {
    if pkts.is_empty() {
        *state = next;
        return true;
    }
    // With no MIDI client the endpoint never drains and every write would
    // cost the full timeout, slowing the poll. After a failure, skip writes
    // for a while; state stays uncommitted, so the latest state is sent once
    // a client reads again.
    let now = Instant::now().as_millis() as u32;
    if now.wrapping_sub(stat::MIDI_STALLED_AT.load(Ordering::Relaxed)) < MIDI_STALL_BACKOFF_MS
        && stat::MIDI_STALLED.load(Ordering::Relaxed) != 0
    {
        return false;
    }
    let ok = matches!(
        with_timeout(MIDI_TX_TIMEOUT, midi_tx.write_packet(pkts.as_bytes())).await,
        Ok(Ok(()))
    );
    if ok {
        *state = next;
        stat::bump(&stat::MIDI_OK);
        stat::MIDI_STALLED.store(0, Ordering::Relaxed);
    } else {
        stat::bump(&stat::MIDI_FAIL);
        stat::MIDI_STALLED_AT.store(now, Ordering::Relaxed);
        stat::MIDI_STALLED.store(1, Ordering::Relaxed);
    }
    ok
}

/// Send the MIDI packets for one frame.
async fn emit_midi(midi_tx: &mut Midi, pad: usize, frame: PadFrame, state: &mut PadMidiState) {
    let _ = send(midi_tx, state.update(pad, &frame), state).await;
}

type Zones = [ZoneRecognizer; PAD_COUNT];

/// Post every gesture a recogniser produced.
fn post_zone(pad: usize, gestures: hhkb_studio_re_proto::zones::Gestures) {
    let now = Instant::now().as_millis();
    for g in gestures.iter() {
        stat::bump(&stat::ZONE_EVENTS);
        zonekeys::post(pad, g, now);
    }
}

/// Force a Note Off for a pad that was touched, so the host never keeps a
/// stuck gate when the pad goes away. State is unchanged if the write failed;
/// the attached loop then retries until the host takes it.
async fn force_release(
    midi_tx: &mut Midi,
    pad: usize,
    state: &mut PadMidiState,
    zones: &mut Zones,
) {
    post_zone(pad, zones[pad].lost());
    let _ = send(midi_tx, state.release(pad), state).await;
}

/// Force Note Off on every pad that is still marked touched.
async fn release_all(
    midi_tx: &mut Midi,
    states: &mut [PadMidiState; PAD_COUNT],
    zones: &mut Zones,
) {
    for (pad, state) in states.iter_mut().enumerate() {
        force_release(midi_tx, pad, state, zones).await;
    }
}

/// Acknowledge the lease with the bus already dropped, release every held
/// note, and park until the bus may be re-attached.
async fn detach(midi_tx: &mut Midi, states: &mut [PadMidiState; PAD_COUNT], zones: &mut Zones) {
    lease::mark_detached();
    release_all(midi_tx, states, zones).await;
    loop {
        lease::wait_until_released().await;
        if lease::try_reattach() {
            break;
        }
    }
}

/// Run the wake-then-poll touchpad I2C + USB MIDI task.
pub async fn run(mut hw: TouchpadHardware, mut midi_tx: Midi) -> ! {
    lease::register_owner();
    let mut states = [PadMidiState::default(); PAD_COUNT];
    let mut session = PadSession::default();
    // Pads dropped as lost whose `INT` has not been seen high since.
    let mut lost = [false; PAD_COUNT];
    let cfgs = zonekeys::demo_configs();
    let mut zones: Zones = core::array::from_fn(|i| ZoneRecognizer::new(cfgs[i]));

    loop {
        if lease::is_leased() {
            // No pad may stay marked active across a lease: it would be read
            // afterwards without an INT edge, possibly asleep.
            session.stop_all();
            detach(&mut midi_tx, &mut states, &mut zones).await;
        }

        let mut i2c = I2c::new(
            hw.i2c1.reborrow(),
            hw.scl.reborrow(),
            hw.sda.reborrow(),
            hw.tx_dma.reborrow(),
            hw.rx_dma.reborrow(),
            Irqs,
            i2c_config(),
        );
        let mut ints = IntLines([
            &mut hw.int_sl,
            &mut hw.int_fl,
            &mut hw.int_fr,
            &mut hw.int_sr,
        ]);

        // Resync after (re-)attach, but only for pads whose INT is low now.
        // A sleeping pad must never be read: on hardware (2026-12-01) polling
        // all four after boot left one of them holding SCL low until a power
        // cycle. A pad held still through a lease is picked up at its next
        // INT instead.
        ints.wake_low(&mut session, &mut lost);

        stat::ATTACHED.store(1, core::sync::atomic::Ordering::Relaxed);
        'attached: loop {
            // A Note Off whose write failed (host slow, or writes backed off)
            // is still owed: the pad is no longer polled, so nothing else
            // would send it.
            let mut owed = false;
            for (pad, state) in states.iter_mut().enumerate() {
                if state.touched && !session.pads[pad].is_active() {
                    owed |= !send(&mut midi_tx, state.release(pad), state).await;
                }
            }
            // No edge wait was armed during those writes; catch an `INT` that
            // fell meanwhile by its level.
            ints.wake_low(&mut session, &mut lost);
            if !session.any_active() {
                // Idle: no I2C traffic until an INT edge or a lease. An owed
                // Note Off is retried on a timer.
                let retry = async {
                    match owed {
                        true => Timer::after(Duration::from_millis(MIDI_STALL_BACKOFF_MS as u64)).await,
                        false => core::future::pending().await,
                    }
                };
                match select3(lease::wait_for_lease(), ints.wait(), retry).await {
                    Either3::First(()) => break 'attached,
                    Either3::Second(pad) => {
                        stat::bump(&stat::WAKES[pad]);
                        session.pads[pad].wake();
                    }
                    Either3::Third(()) => continue 'attached,
                }
            }

            let deadline = Instant::now() + Duration::from_millis(POLL_PERIOD_MS);
            for pad in 0..PAD_COUNT {
                if lease::is_leased() {
                    break 'attached;
                }
                if !session.pads[pad].is_active() {
                    continue;
                }
                let read = read_pad(&mut i2c, PAD_ADDRS[pad]).await;
                let state = &mut states[pad];
                match session.pads[pad].on_read(read, Instant::now().as_millis()) {
                    Step::Emit(frame) => {
                        let s = Sample::from_frame(&frame);
                        post_zone(pad, zones[pad].update(Instant::now().as_millis(), s));
                        emit_midi(&mut midi_tx, pad, frame, state).await;
                    }
                    Step::EmitAndIdle(frame) => {
                        let s = Sample::from_frame(&frame);
                        post_zone(pad, zones[pad].update(Instant::now().as_millis(), s));
                        emit_midi(&mut midi_tx, pad, frame, state).await;
                        force_release(&mut midi_tx, pad, state, &mut zones).await;
                    }
                    Step::Retry => {}
                    Step::Lost => {
                        stat::bump(&stat::LOST);
                        lost[pad] = true;
                        force_release(&mut midi_tx, pad, state, &mut zones).await;
                    }
                }
            }
            ints.wake_low(&mut session, &mut lost);
            if !session.any_active() {
                continue;
            }

            // Wait out the period. A lease cuts it short; an edge from a pad
            // not yet polled starts the next pass at once.
            loop {
                match select3(lease::wait_for_lease(), Timer::at(deadline), ints.wait()).await {
                    Either3::First(()) => break 'attached,
                    Either3::Second(()) => break,
                    Either3::Third(pad) if !session.pads[pad].is_active() => {
                        stat::bump(&stat::WAKES[pad]);
                        session.pads[pad].wake();
                        break;
                    }
                    Either3::Third(_) => {}
                }
            }
        }

        // Drop I2c before acknowledging detach so PB8/PB9 return to Hi-Z.
        drop(ints);
        drop(i2c);
        stat::ATTACHED.store(0, core::sync::atomic::Ordering::Relaxed);
        session.stop_all();
        stat::bump(&stat::DETACHES);
        detach(&mut midi_tx, &mut states, &mut zones).await;
    }
}
