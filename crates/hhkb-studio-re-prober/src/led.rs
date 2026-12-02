//! Hardware-verified 4x3 multiplexed RGB LED driver & counter-test step engine.
//!
//! Confirmed wiring on PD-ID100 rev A2:
//! - `PA14`: LED power-rail gate, push-pull (`HIGH` = rail on). Restored to `AF0`
//!   pull-down on exit so SWD stays usable.
//! - `PA8` = Red, `PA9` = Green, `PA10` = Blue (active-low, open-drain).
//! - `PA4`..`PA7` = LED 1..4 left-to-right (open-drain select, `LOW` = selected).
//!
//! Every pin change goes through `apply_pin`, which follows the driver contract
//! in `docs/led-protocol.md`: `PA4..PA10` are only ever open-drain, and a pin
//! never passes through push-pull `HIGH` unless the step asked for it.
//! Electrical states and log formats are specified in
//! `docs/counter-test-protocol.md`.

use core::fmt::Write as _;

use embassy_futures::select::{Either, select};
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals::{Moder, Ospeedr, Ot, Pupdr};
use embassy_time::{Duration, Instant, Timer};
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::shell::Reply;

const SELECT_PINS: [usize; 4] = [4, 5, 6, 7];
const COLOR_PINS: [usize; 3] = [8, 9, 10]; // R, G, B (active-low)
const ALL_PINS: [usize; 7] = [4, 5, 6, 7, 8, 9, 10];
const RAIL_PIN: usize = 14;
/// Readback order: `PA4..PA7`, `PA8..PA10`, `PA14`.
const READBACK_PINS: [usize; 8] = [4, 5, 6, 7, 8, 9, 10, 14];

/// Raw ADC1 register addresses (STM32L433, RM0394). Raw access keeps the bit
/// positions explicit and avoids depending on PAC field names.
const ADC1: usize = 0x5004_0000;
const ADC_CCR: usize = 0x5004_0308;
const ADC_ISR: usize = ADC1 + 0x00;
const ADC_CR: usize = ADC1 + 0x08;
const ADC_CFGR: usize = ADC1 + 0x0C;
const ADC_SMPR1: usize = ADC1 + 0x14;
const ADC_SMPR2: usize = ADC1 + 0x18;
const ADC_SQR1: usize = ADC1 + 0x30;
const ADC_DR: usize = ADC1 + 0x40;
const VREFINT_CAL: usize = 0x1FFF_75AA;
/// Upper bound on every ADC busy-wait, so a stuck ADC cannot starve the watchdog.
const ADC_SPIN_CAP: u32 = 200_000;

/// Bound on one log line. A host that is reading takes a packet every 1 ms
/// frame; past this the host is treated as gone (see `Run::say`). Two lines
/// per step stay well under the 500 ms minimum hold.
const LOG_TIMEOUT: Duration = Duration::from_millis(100);

/// `out!` with a bounded write: `false` when the line did not go out within
/// `LOG_TIMEOUT`. For the legacy patterns, which stop on it.
macro_rules! say {
    ($con:expr, $($arg:tt)*) => {{
        let mut s = heapless::String::<160>::new();
        let _ = write!(s, $($arg)*);
        $con.try_line(&s, LOG_TIMEOUT).await
    }};
}

/// One log line of the step engine, through `Run::say`.
macro_rules! emit {
    ($run:expr, $($arg:tt)*) => {{
        let mut s = heapless::String::<160>::new();
        let _ = write!(s, $($arg)*);
        $run.say(&s).await
    }};
}

const TESTS: [&str; 6] = ["rail", "sel", "bright", "leak", "adc", "odmux"];
const USAGE: &str = "usage: AT+LEDTEST=<rail|sel|bright|leak|adc|odmux|sweep|mux|mask|muxmask>[,opts]";

type Label = heapless::String<48>;

/// Pin states of the driver contract. `OL`/`OZ` are open-drain low/released,
/// `PH`/`PL` push-pull, `IN`/`ID`/`IU` input (none/down/up), `AN` analog.
/// `AF` (AF0 pull-down) is only ever read back, never requested.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    OL,
    OZ,
    PH,
    PL,
    IN,
    ID,
    IU,
    AN,
    AF,
}

use State::*;

impl State {
    fn name(self) -> &'static str {
        match self {
            OL => "OL",
            OZ => "OZ",
            PH => "PH",
            PL => "PL",
            IN => "IN",
            ID => "ID",
            IU => "IU",
            AN => "AN",
            AF => "AF",
        }
    }
}

/// One counter-test step: rail state, the four selects, the three colours.
struct Step {
    label: Label,
    rail: State,
    sel: [State; 4],
    col: [State; 3],
}

/// Marker for "stop the test": a byte arrived, a readback failed, or the
/// line closed or stalled outside `loop`. The footer is still attempted.
struct Stop;

/// 3-bit RGB colour mask (`bit0=R(PA8), bit1=G(PA9), bit2=B(PA10)`).
#[derive(Clone, Copy)]
struct Rgb(u8);

impl Rgb {
    const OFF: Self = Self(0b000);
    const RED: Self = Self(0b001);
    const GREEN: Self = Self(0b010);
    const BLUE: Self = Self(0b100);
    const YELLOW: Self = Self(0b011);
    const MAGENTA: Self = Self(0b101);
    const CYAN: Self = Self(0b110);
    const WHITE: Self = Self(0b111);

    fn name(self) -> &'static str {
        match self.0 {
            0b001 => "R",
            0b010 => "G",
            0b100 => "B",
            0b011 => "Y",
            0b101 => "M",
            0b110 => "C",
            0b111 => "W",
            _ => "OFF",
        }
    }

    /// Open-drain states for `PA8`, `PA9`, `PA10`: `OL` for lit channels.
    fn col_states(self) -> [State; 3] {
        [1, 2, 4].map(|bit| if self.0 & bit != 0 { OL } else { OZ })
    }
}

struct LedGuard;

impl Drop for LedGuard {
    fn drop(&mut self) {
        release_all();
    }
}

fn set_pin_level(pin: usize, high: bool) {
    debug_assert!((4..=10).contains(&pin) || pin == RAIL_PIN);
    pac::GPIOA.bsrr().write(|w| {
        if high {
            w.set_bs(pin, true);
        } else {
            w.set_br(pin, true);
        }
    });
}

/// Reconfigures one pin to `state`. Order, all inside one critical section:
/// AFR, OSPEEDR, ODR (via BSRR), OTYPER, PUPDR, and MODER last. A pin therefore
/// reaches push-pull `HIGH` only when `PH` was requested.
fn apply_pin(pin: usize, state: State) {
    let (moder, pull) = match state {
        OL | OZ | PH | PL => (Moder::OUTPUT, Pupdr::FLOATING),
        IN => (Moder::INPUT, Pupdr::FLOATING),
        ID => (Moder::INPUT, Pupdr::PULL_DOWN),
        IU => (Moder::INPUT, Pupdr::PULL_UP),
        AN => (Moder::ANALOG, Pupdr::FLOATING),
        AF => (Moder::ALTERNATE, Pupdr::PULL_DOWN),
    };
    let push_pull = matches!(state, PH | PL | AF);
    let level = match state {
        OL | PL => Some(false),
        OZ | PH => Some(true),
        _ => None,
    };
    let r = pac::GPIOA;
    cortex_m::interrupt::free(|_| {
        r.afr(pin / 8).modify(|w| w.set_afr(pin % 8, 0));
        r.ospeedr().modify(|w| w.set_ospeedr(pin, Ospeedr::LOW_SPEED));
        if let Some(high) = level {
            set_pin_level(pin, high);
        }
        let ot = if push_pull { Ot::PUSH_PULL } else { Ot::OPEN_DRAIN };
        r.otyper().modify(|w| w.set_ot(pin, ot));
        r.pupdr().modify(|w| w.set_pupdr(pin, pull));
        r.moder().modify(|w| w.set_moder(pin, moder));
    });
}

/// Reads a pin's state back from MODER, OTYPER, PUPDR and ODR, plus its IDR.
fn decode(pin: usize) -> (State, bool) {
    let r = pac::GPIOA;
    let moder = (r.moder().read().0 >> (2 * pin)) & 3;
    let otyper = (r.otyper().read().0 >> pin) & 1;
    let pupdr = (r.pupdr().read().0 >> (2 * pin)) & 3;
    let odr = (r.odr().read().0 >> pin) & 1 != 0;
    let idr = (r.idr().read().0 >> pin) & 1 != 0;
    let state = match moder {
        0 => match pupdr {
            1 => IU,
            2 => ID,
            _ => IN,
        },
        1 => match (otyper, odr) {
            (1, false) => OL,
            (1, true) => OZ,
            (_, false) => PL,
            (_, true) => PH,
        },
        2 => AF,
        _ => AN,
    };
    (state, idr)
}

/// Applies a full drive: colours released, selects, rail, a 20 ms settle, then
/// the colours. Every call reconfigures all eight pins.
async fn drive(rail: State, sel: [State; 4], col: [State; 3]) {
    for &p in &COLOR_PINS {
        apply_pin(p, OZ);
    }
    for (&p, s) in SELECT_PINS.iter().zip(sel) {
        apply_pin(p, s);
    }
    apply_pin(RAIL_PIN, rail);
    Timer::after(Duration::from_millis(20)).await;
    for (&p, s) in COLOR_PINS.iter().zip(col) {
        apply_pin(p, s);
    }
}

/// Blank gap: rail `PL`, every colour and select released.
fn gap_state() {
    for &p in &COLOR_PINS {
        apply_pin(p, OZ);
    }
    for &p in &SELECT_PINS {
        apply_pin(p, OZ);
    }
    apply_pin(RAIL_PIN, PL);
}

/// Leaves `PA4..=PA10` open-drain released and returns `PA14` to `AF0`
/// pull-down. Called on every exit path through `LedGuard`. The pins are not
/// put in analog mode: the select nodes may sit above 3.6 V while the rail
/// decays, and that voltage is not measured yet.
pub fn release_all() {
    cortex_m::interrupt::free(|_| {
        for p in COLOR_PINS.into_iter().chain(SELECT_PINS) {
            set_pin_level(p, true); // released
        }
        set_pin_level(RAIL_PIN, false);
    });
    // Drop cannot await. Give the rail time to decay before `PA14` leaves output mode.
    cortex_m::asm::delay(16_000 * 5);
    for pin in ALL_PINS {
        apply_pin(pin, OZ);
    }
    apply_pin(RAIL_PIN, AF);
}

fn mux_on(slot: usize, rgb: Rgb) {
    for &p in &COLOR_PINS {
        apply_pin(p, OZ);
    }
    apply_pin(SELECT_PINS[slot], OL);
    for (&p, s) in COLOR_PINS.iter().zip(rgb.col_states()) {
        apply_pin(p, s);
    }
}

fn mux_off(slot: usize) {
    for &p in &COLOR_PINS {
        apply_pin(p, OZ);
    }
    apply_pin(SELECT_PINS[slot], OZ);
}

/// Static mask: colours released, selects `OL` where the bit is set, then the
/// active colours `OL`.
fn set_mask(mask: u8, rgb: Rgb) {
    for &p in &COLOR_PINS {
        apply_pin(p, OZ);
    }
    for (i, &p) in SELECT_PINS.iter().enumerate() {
        apply_pin(p, if (mask >> i) & 1 != 0 { OL } else { OZ });
    }
    for (&p, s) in COLOR_PINS.iter().zip(rgb.col_states()) {
        apply_pin(p, s);
    }
}

async fn sleep_or_cancel(con: &mut Console<'_>, dur: Duration) -> bool {
    matches!(select(con.read_byte(), Timer::after(dur)).await, Either::First(_))
}

/// Fast left <-> right RGB sweep (90 ms/step across R, G, B, C, M, Y, W).
async fn run_sweep(con: &mut Console<'_>) -> bool {
    let passes = [
        (Rgb::RED, true),
        (Rgb::GREEN, false),
        (Rgb::BLUE, true),
        (Rgb::CYAN, false),
        (Rgb::MAGENTA, true),
        (Rgb::YELLOW, false),
        (Rgb::WHITE, true),
    ];
    for (rgb, ltr) in passes {
        if !say!(con, "+LED: mode=sweep color={} dir={}", rgb.name(), if ltr { "LR" } else { "RL" }) {
            return true;
        }
        for step in 0..4usize {
            let idx = if ltr { step } else { 3 - step };
            set_mask(1 << idx, rgb);
            if sleep_or_cancel(con, Duration::from_millis(90)).await {
                return true;
            }
        }
    }
    set_mask(0, Rgb::OFF);
    false
}

/// Time-division multiplex 4 independent colours (LED1=R, LED2=G, LED3=B,
/// LED4=W) for 2 seconds at ~250 Hz full-frame refresh (1 ms/slot).
async fn run_mux(con: &mut Console<'_>) -> bool {
    let frame = [Rgb::RED, Rgb::GREEN, Rgb::BLUE, Rgb::WHITE];
    if !say!(con, "+LED: mode=mux led1=R led2=G led3=B led4=W") {
        return true;
    }
    let start = Instant::now();
    let mut slot = 0usize;
    while start.elapsed() < Duration::from_millis(2000) {
        mux_on(slot, frame[slot]);
        let cancel = sleep_or_cancel(con, Duration::from_millis(1)).await;
        mux_off(slot);
        if cancel {
            return true;
        }
        slot = (slot + 1) & 3;
    }
    set_mask(0, Rgb::OFF);
    false
}

/// Full 16-state on/off combination table (`0b0000..=0b1111`, 300 ms/state).
async fn run_mask_table(con: &mut Console<'_>) -> bool {
    for mask in 0u8..16 {
        set_mask(mask, Rgb::WHITE);
        if !say!(
            con,
            "+LED: mode=mask bits={:04b} l1={} l2={} l3={} l4={}",
            mask,
            mask & 1,
            (mask >> 1) & 1,
            (mask >> 2) & 1,
            (mask >> 3) & 1
        ) {
            return true;
        }
        if sleep_or_cancel(con, Duration::from_millis(300)).await {
            return true;
        }
    }
    set_mask(0, Rgb::OFF);
    false
}

/// Full 16-state table rendered with 4 independent colours (LED1=R, LED2=G,
/// LED3=B, LED4=W via 1 ms/slot TDM).
async fn run_mux_mask(con: &mut Console<'_>) -> bool {
    let palette = [Rgb::RED, Rgb::GREEN, Rgb::BLUE, Rgb::WHITE];
    for mask in 0u8..16 {
        if !say!(
            con,
            "+LED: mode=muxmask bits={:04b} l1={} l2={} l3={} l4={}",
            mask,
            if mask & 1 != 0 { "R" } else { "." },
            if (mask >> 1) & 1 != 0 { "G" } else { "." },
            if (mask >> 2) & 1 != 0 { "B" } else { "." },
            if (mask >> 3) & 1 != 0 { "W" } else { "." }
        ) {
            return true;
        }
        let start = Instant::now();
        let mut slot = 0usize;
        while start.elapsed() < Duration::from_millis(350) {
            let lit = (mask >> slot) & 1 != 0;
            if lit {
                mux_on(slot, palette[slot]);
            }
            let cancel = sleep_or_cancel(con, Duration::from_millis(1)).await;
            if lit {
                mux_off(slot);
            }
            if cancel {
                set_mask(0, Rgb::OFF);
                return true;
            }
            slot = (slot + 1) & 3;
        }
    }
    set_mask(0, Rgb::OFF);
    false
}

#[derive(Clone, Copy)]
struct Opts {
    hold: Option<u64>,
    gap: Option<u64>,
    manual: bool,
    looping: bool,
    an: bool,
    power: &'static str,
}

fn ranged(value: &str, lo: u64, hi: u64) -> Result<u64, &'static str> {
    match value.parse::<u64>() {
        Ok(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err("option out of range"),
    }
}

fn parse_opts(args: &[&str]) -> Result<Opts, &'static str> {
    let mut o = Opts { hold: None, gap: None, manual: false, looping: false, an: false, power: "usb" };
    for &arg in args {
        if let Some((key, value)) = arg.split_once('=') {
            match key {
                "hold" => o.hold = Some(ranged(value, 500, 30_000)?),
                "gap" => o.gap = Some(ranged(value, 500, 10_000)?),
                "power" => {
                    o.power = match value {
                        "usb" => "usb",
                        "usbbat" => "usbbat",
                        "bat" => "bat",
                        _ => return Err("power must be usb, usbbat or bat"),
                    }
                }
                _ => return Err(USAGE),
            }
        } else {
            match arg {
                "manual" => o.manual = true,
                "loop" => o.looping = true,
                "an" => o.an = true,
                _ => return Err(USAGE),
            }
        }
    }
    if o.manual && o.looping {
        // `manual` waits on the host, `loop` must run without one.
        return Err("manual and loop exclude each other");
    }
    Ok(o)
}

fn default_hold_gap(test: &str) -> (u64, u64) {
    match test {
        "rail" | "sel" => (3000, 1500),
        "bright" | "odmux" => (4000, 1500),
        "leak" => (5000, 2000),
        _ => (0, 0),
    }
}

/// Runtime state of one `AT+LEDTEST` run.
struct Run<'a, 'c> {
    con: &'a mut Console<'c>,
    name: &'static str,
    total: usize,
    hold_ms: u64,
    gap_ms: u64,
    manual: bool,
    looping: bool,
    /// `loop` only: the host is gone or not reading. Logging is suppressed
    /// and RX is not polled until a probe line goes through again.
    detached: bool,
    t0: Instant,
}

impl Run<'_, '_> {
    /// Sends one log line, never taking longer than `LOG_TIMEOUT`. A line
    /// that does not go out stops the test, except in `loop`, where the run
    /// detaches and keeps cycling. While detached, each line is preceded by a
    /// bare CR LF probe: it goes out only once the host takes packets again,
    /// and terminates whatever fragment the lost line left queued.
    async fn say(&mut self, text: &str) -> Result<(), Stop> {
        if self.detached {
            if !self.con.try_line("", LOG_TIMEOUT).await {
                return Ok(());
            }
            self.detached = false;
        }
        if self.con.try_line(text, LOG_TIMEOUT).await {
            Ok(())
        } else if self.looping {
            self.detached = true;
            Ok(())
        } else {
            Err(Stop)
        }
    }
}

fn fmt_label(args: core::fmt::Arguments<'_>) -> Label {
    let mut s = Label::new();
    let _ = s.write_fmt(args);
    s
}

const RAIL_STEPS: [(State, State); 6] = [(PL, OZ), (PL, OL), (PL, PH), (PH, OL), (PH, OZ), (PL, OL)];
const BRIGHT_COLOURS: [(&str, [State; 3]); 4] = [
    ("R", [OL, OZ, OZ]),
    ("G", [OZ, OL, OZ]),
    ("B", [OZ, OZ, OL]),
    ("W", [OL, OL, OL]),
];
const LEAK_STEPS: [(&str, [State; 3]); 8] = [
    ("all-OZ", [OZ, OZ, OZ]),
    ("all-PH", [PH, PH, PH]),
    ("all-IN", [IN, IN, IN]),
    ("all-AN", [AN, AN, AN]),
    ("PA8-PH", [PH, OZ, OZ]),
    ("PA9-PH", [OZ, PH, OZ]),
    ("PA10-PH", [OZ, OZ, PH]),
    ("all-OZ", [OZ, OZ, OZ]),
];
/// Odmux frames: one `Rgb` per LED 1..4.
const ODMUX_FRAMES: [[Rgb; 4]; 5] = [
    [Rgb::RED, Rgb::GREEN, Rgb::BLUE, Rgb::WHITE],
    [Rgb::WHITE, Rgb::BLUE, Rgb::GREEN, Rgb::RED],
    [Rgb::RED, Rgb::OFF, Rgb::OFF, Rgb::OFF],
    [Rgb::OFF, Rgb::OFF, Rgb::OFF, Rgb::BLUE],
    [Rgb::OFF, Rgb::OFF, Rgb::OFF, Rgb::OFF],
];

/// Builds the step table of a step-based test. Odmux and adc are not tables.
fn build_steps(test: &str, an: bool) -> heapless::Vec<Step, 32> {
    let mut v: heapless::Vec<Step, 32> = heapless::Vec::new();
    match test {
        "rail" => {
            for (rail, s) in RAIL_STEPS {
                let label = fmt_label(format_args!("rail={} sel={}", rail.name(), s.name()));
                let _ = v.push(Step { label, rail, sel: [s; 4], col: [OL, OZ, OZ] });
            }
        }
        "sel" => {
            let states: &[State] = if an { &[OZ, OL, PH, IN, AN, ID, OL] } else { &[OZ, OL, PH, IN, ID, OL] };
            for k in 0..4 {
                for &s in states {
                    let mut sel = [OZ; 4];
                    sel[k] = s;
                    let label = fmt_label(format_args!("L{}-{}", k + 1, s.name()));
                    let _ = v.push(Step { label, rail: PH, sel, col: [OL, OZ, OZ] });
                }
            }
        }
        "bright" => {
            for (pair, pname) in [((0usize, 1usize), "P12"), ((2, 3), "P34")] {
                for (cname, col) in BRIGHT_COLOURS {
                    for (variant, left, right) in [('a', OL, OL), ('b', OL, PH), ('c', PH, OL)] {
                        let mut sel = [OZ; 4];
                        sel[pair.0] = left;
                        sel[pair.1] = right;
                        let label = fmt_label(format_args!(
                            "{}-{}-{} left={} right={}",
                            pname,
                            cname,
                            variant,
                            left.name(),
                            right.name()
                        ));
                        let _ = v.push(Step { label, rail: PH, sel, col });
                    }
                }
            }
        }
        "leak" => {
            // Step numbers are the row numbers of LED-5 in
            // docs/counter-test-protocol.md, so the `AN` row is never dropped:
            // without `an` it runs as a released (`OZ`) placeholder.
            for (name, col) in LEAK_STEPS {
                let skip = col[0] == AN && !an;
                let col = if skip { [OZ; 3] } else { col };
                let label = if skip {
                    fmt_label(format_args!("{}-skipped", name))
                } else {
                    fmt_label(format_args!("{}", name))
                };
                let _ = v.push(Step { label, rail: PH, sel: [OL; 4], col });
            }
        }
        _ => {}
    }
    v
}

/// Waits until `deadline`. Without `manual`, any byte aborts; a closed line
/// aborts too, except in `loop`, where it detaches the run and the wait goes on.
async fn pause_until(run: &mut Run<'_, '_>, deadline: Instant) -> Result<(), Stop> {
    if run.manual || run.detached {
        Timer::at(deadline).await;
        return Ok(());
    }
    match select(run.con.read_byte(), Timer::at(deadline)).await {
        Either::First(Some(_)) => Err(Stop),
        Either::First(None) if run.looping => {
            run.detached = true;
            Timer::at(deadline).await;
            Ok(())
        }
        Either::First(None) => Err(Stop),
        Either::Second(()) => Ok(()),
    }
}

async fn pause(run: &mut Run<'_, '_>, dur: Duration) -> Result<(), Stop> {
    pause_until(run, Instant::now() + dur).await
}

/// True while the USB bus is suspended: the host went idle or was unplugged
/// (there is no VBUS sensing, so an unplug looks like a suspend).
fn bus_suspended() -> bool {
    pac::USB.cntr().read().fsusp()
}

/// Manual mode: keeps the step applied, or `frame` multiplexed, until a key
/// arrives. `q`, Esc, a closed line or a suspended bus abort.
async fn wait_key(run: &mut Run<'_, '_>, frame: Option<&[Rgb; 4]>) -> Result<(), Stop> {
    let tick = Duration::from_millis(if frame.is_some() { 1 } else { 50 });
    let mut slot = 0usize;
    loop {
        if bus_suspended() {
            return Err(Stop);
        }
        if let Some(f) = frame {
            mux_on(slot, f[slot]);
        }
        let r = select(run.con.read_byte(), Timer::after(tick)).await;
        if frame.is_some() {
            mux_off(slot);
            slot = (slot + 1) & 3;
        }
        match r {
            Either::First(Some(b'q') | Some(0x1B) | None) => return Err(Stop),
            Either::First(Some(_)) => return Ok(()),
            Either::Second(()) => {}
        }
    }
}

async fn print_step(
    run: &mut Run<'_, '_>,
    n: usize,
    rail: State,
    sel: [State; 4],
    col: [State; 3],
    label: &str,
) -> Result<(), Stop> {
    let t = run.t0.elapsed().as_millis();
    emit!(
        run,
        "+LEDSTEP: t={} test={} step={}/{} rail={} PA4={} PA5={} PA6={} PA7={} PA8={} PA9={} PA10={} label={}",
        t,
        run.name,
        n,
        run.total,
        rail.name(),
        sel[0].name(),
        sel[1].name(),
        sel[2].name(),
        sel[3].name(),
        col[0].name(),
        col[1].name(),
        col[2].name(),
        label
    )
}

/// Reads all eight pins back, prints `+LEDREG`, and aborts on any mismatch.
/// `want` is ordered as `READBACK_PINS`.
async fn readback(run: &mut Run<'_, '_>, n: usize, want: &[State; 8]) -> Result<(), Stop> {
    let mut line = heapless::String::<160>::new();
    let mut bad = None;
    for (i, &pin) in READBACK_PINS.iter().enumerate() {
        let (got, idr) = decode(pin);
        let _ = write!(line, " PA{}={}/idr{}", pin, got.name(), idr as u8);
        let idr_bad = match got {
            OL | PL => idr,
            PH => !idr,
            _ => false,
        };
        if bad.is_none() && (got != want[i] || idr_bad) {
            bad = Some((pin, want[i], got, idr));
        }
    }
    emit!(run, "+LEDREG: step={}{}", n, line)?;
    match bad {
        None => Ok(()),
        Some((pin, w, got, idr)) => {
            emit!(run, "+LEDERR: step={} pin=PA{} want={} got={}/idr{}", n, pin, w.name(), got.name(), idr as u8)?;
            Err(Stop)
        }
    }
}

/// Step 6 of the step engine: print the step, read back, abort on mismatch.
/// Returns when the step was applied: its hold counts from there, so the log
/// lines (bounded by `LOG_TIMEOUT`) never lengthen it.
async fn apply_step(run: &mut Run<'_, '_>, n: usize, step: &Step) -> Result<Instant, Stop> {
    drive(step.rail, step.sel, step.col).await;
    let start = Instant::now();
    print_step(run, n, step.rail, step.sel, step.col, step.label.as_str()).await?;
    let want = [step.sel[0], step.sel[1], step.sel[2], step.sel[3], step.col[0], step.col[1], step.col[2], step.rail];
    readback(run, n, &want).await?;
    Ok(start)
}

/// After a unit's hold: manual mode keeps the unit applied until a key
/// (`q` or Esc aborts), then logs the gap. A timed gap separates units; the
/// last unit simply drops to the gap state.
async fn between(run: &mut Run<'_, '_>, n: usize, last: bool, frame: Option<&[Rgb; 4]>) -> Result<(), Stop> {
    if run.manual {
        wait_key(run, frame).await?;
    }
    gap_state();
    let start = Instant::now();
    if last && !run.manual {
        return Ok(());
    }
    let t = run.t0.elapsed().as_millis();
    emit!(run, "+LEDGAP: t={} after={}", t, n)?;
    if last {
        return Ok(());
    }
    pause_until(run, start + Duration::from_millis(run.gap_ms)).await
}

/// Loop sync marker: all selects `OL`, green `OL`, rail `PH`, three 300 ms
/// on/off pulses, then a 2000 ms gap.
async fn sync_marker(run: &mut Run<'_, '_>) -> Result<(), Stop> {
    for _ in 0..3 {
        drive(PH, [OL; 4], [OZ, OL, OZ]).await;
        pause(run, Duration::from_millis(300)).await?;
        gap_state();
        pause(run, Duration::from_millis(300)).await?;
    }
    pause(run, Duration::from_millis(2000)).await
}

async fn run_steps(run: &mut Run<'_, '_>, steps: &[Step]) -> Result<(), Stop> {
    loop {
        if run.looping {
            sync_marker(run).await?;
        }
        for (i, step) in steps.iter().enumerate() {
            let n = i + 1;
            let start = apply_step(run, n, step).await?;
            pause_until(run, start + Duration::from_millis(run.hold_ms)).await?;
            between(run, n, n == steps.len(), None).await?;
        }
        if !run.looping {
            return Ok(());
        }
    }
}

/// One odmux frame: open-drain 1 ms slots until `until`. Each slot drives one
/// select low with its colours, then releases everything.
async fn mux_run(run: &mut Run<'_, '_>, frame: &[Rgb; 4], until: Instant) -> Result<(), Stop> {
    let mut slot = 0usize;
    while Instant::now() < until {
        mux_on(slot, frame[slot]);
        let r = pause(run, Duration::from_millis(1)).await;
        mux_off(slot);
        r?;
        slot = (slot + 1) & 3;
    }
    Ok(())
}

fn frame_label(frame: &[Rgb; 4]) -> Label {
    let mut s = Label::new();
    for (i, c) in frame.iter().enumerate() {
        let name = if c.0 == 0 { "off" } else { c.name() };
        let _ = write!(s, "{}L{}={}", if i == 0 { "" } else { " " }, i + 1, name);
    }
    s
}

async fn run_odmux(run: &mut Run<'_, '_>) -> Result<(), Stop> {
    let total = ODMUX_FRAMES.len();
    loop {
        if run.looping {
            sync_marker(run).await?;
        }
        for (i, frame) in ODMUX_FRAMES.iter().enumerate() {
            let n = i + 1;
            // Readback at frame start with select 0 active. The mux loop runs
            // after this and is not read back.
            let sel = [OL, OZ, OZ, OZ];
            let col = [OZ; 3];
            drive(PH, sel, col).await;
            let start = Instant::now();
            let label = frame_label(frame);
            print_step(run, n, PH, sel, col, label.as_str()).await?;
            readback(run, n, &[OL, OZ, OZ, OZ, OZ, OZ, OZ, PH]).await?;
            mux_run(run, frame, start + Duration::from_millis(run.hold_ms)).await?;
            between(run, n, n == total, Some(frame)).await?;
        }
        if !run.looping {
            return Ok(());
        }
    }
}

/// ADC1 on for the duration of the adc test. `Drop` tears it down on every
/// exit path.
struct AdcOn;

fn reg_read(addr: usize) -> u32 {
    // SAFETY: fixed, valid peripheral register addresses on this MCU.
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

fn reg_write(addr: usize, value: u32) {
    // SAFETY: fixed, valid peripheral register addresses on this MCU.
    unsafe { core::ptr::write_volatile(addr as *mut u32, value) }
}

fn reg_set(addr: usize, bits: u32) {
    reg_write(addr, reg_read(addr) | bits);
}

fn reg_clear(addr: usize, bits: u32) {
    reg_write(addr, reg_read(addr) & !bits);
}

/// Polls `bit` at `addr` until it equals `set`, up to `ADC_SPIN_CAP` reads.
fn wait_for(addr: usize, bit: u32, set: bool) -> bool {
    for _ in 0..ADC_SPIN_CAP {
        if ((reg_read(addr) >> bit) & 1 != 0) == set {
            return true;
        }
    }
    false
}

/// One single conversion on channel `ch` (12-bit, 640.5 cycles).
fn convert(ch: u32) -> Result<u16, &'static str> {
    reg_write(ADC_SQR1, ch << 6);
    reg_write(ADC_ISR, 1 << 2); // clear EOC
    reg_set(ADC_CR, 1 << 2); // ADSTART
    if !wait_for(ADC_ISR, 2, true) {
        return Err("conversion timeout");
    }
    Ok((reg_read(ADC_DR) & 0xFFF) as u16)
}

impl AdcOn {
    fn init(&self) -> Result<(), &'static str> {
        pac::RCC.ahb2enr().modify(|w| w.set_adcen(true));
        // CKMODE = HCLK/1, VREFEN for the VREFINT reference.
        let ccr = (reg_read(ADC_CCR) & !(0b11 << 16)) | (0b01 << 16) | (1 << 22);
        reg_write(ADC_CCR, ccr);
        cortex_m::asm::delay(16 * 15); // VREFINT start-up, about 15 us at 16 MHz
        reg_clear(ADC_CR, 1 << 29); // leave deep power-down
        reg_set(ADC_CR, 1 << 28); // ADVREGEN
        cortex_m::asm::delay(16 * 20); // regulator start-up, 20 us
        reg_clear(ADC_CR, 1); // ADEN must be 0 for calibration
        reg_set(ADC_CR, 1 << 31); // ADCAL
        if !wait_for(ADC_CR, 31, false) {
            return Err("calibration timeout");
        }
        reg_write(ADC_ISR, 1); // clear ADRDY
        reg_set(ADC_CR, 1); // ADEN
        if !wait_for(ADC_ISR, 0, true) {
            return Err("adrdy timeout");
        }
        reg_write(ADC_CFGR, 0); // 12-bit, right-aligned, single
        reg_write(ADC_SMPR1, 0x3FFF_FFFF); // channels 0..9, 640.5 cycles
        reg_write(ADC_SMPR2, 0x07FF_FFFF); // channels 10..18, 640.5 cycles
        Ok(())
    }
}

impl Drop for AdcOn {
    fn drop(&mut self) {
        if reg_read(ADC_CR) & 1 != 0 {
            reg_set(ADC_CR, 1 << 1); // ADDIS
            wait_for(ADC_CR, 0, false);
        }
        reg_clear(ADC_CCR, 1 << 22); // VREFEN
        pac::RCC.ahb2enr().modify(|w| w.set_adcen(false));
    }
}

/// Per select pin and rail state: IN, ID, IU reads, then an analog window for
/// eight conversions, then open-drain released.
async fn run_adc(run: &mut Run<'_, '_>) -> Result<(), Stop> {
    let adc = AdcOn;
    if let Err(e) = adc.init() {
        emit!(run, "+LEDADC: error={}", e)?;
        return Err(Stop);
    }
    for rail in [PL, PH] {
        drive(rail, [OZ; 4], [OZ; 3]).await;
        pause(run, Duration::from_millis(50)).await?;
        let vref = match convert(0) {
            Ok(v) => u32::from(v),
            Err(e) => {
                emit!(run, "+LEDADC: error={}", e)?;
                return Err(Stop);
            }
        };
        // SAFETY: factory calibration word in system memory, read-only.
        let cal = u32::from(unsafe { core::ptr::read_volatile(VREFINT_CAL as *const u16) });
        let vdda = if vref == 0 { 0 } else { 3000 * cal / vref };
        for &pin in &SELECT_PINS {
            apply_pin(pin, IN);
            pause(run, Duration::from_millis(2)).await?;
            let din = decode(pin).1;
            apply_pin(pin, ID);
            pause(run, Duration::from_millis(2)).await?;
            let dpd = decode(pin).1;
            apply_pin(pin, IU);
            pause(run, Duration::from_millis(2)).await?;
            let dpu = decode(pin).1;

            apply_pin(pin, AN);
            cortex_m::asm::delay(16_000); // 1 ms settle
            let ch = pin as u32 + 5; // PA4..PA7 = IN9..IN12
            let (mut min, mut max, mut sum) = (u32::MAX, 0u32, 0u32);
            let mut err = None;
            for _ in 0..8 {
                match convert(ch) {
                    Ok(v) => {
                        let v = u32::from(v);
                        min = min.min(v);
                        max = max.max(v);
                        sum += v;
                    }
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            apply_pin(pin, OZ);
            if let Some(e) = err {
                emit!(run, "+LEDADC: error={}", e)?;
                return Err(Stop);
            }
            let mut mv = heapless::String::<12>::new();
            if max >= 4090 {
                let _ = mv.push_str("sat");
            } else {
                let _ = write!(mv, "{}", (sum / 8) * vdda / 4095);
            }
            emit!(
                run,
                "+LEDADC: rail={} pin=PA{} ch={} din={} dpd={} dpu={} raw_min={} raw_max={} mv={} vdda={}",
                if rail == PH { "on" } else { "off" },
                pin,
                ch,
                din as u8,
                dpd as u8,
                dpu as u8,
                min,
                max,
                mv.as_str(),
                vdda
            )?;
        }
    }
    Ok(())
}

/// `AT+LEDTEST=<name>[,hold=<ms>][,gap=<ms>][,manual][,loop][,an][,power=<p>]`.
/// Runs a counter-test per `docs/counter-test-protocol.md`. Without `manual`,
/// any RX byte stops the test immediately. With `loop`, losing the host does
/// not: the run keeps cycling silently (see `Run::say`). No name runs `odmux`.
pub async fn test(con: &mut Console<'_>, args: &[&str]) -> Reply {
    let (name, rest): (&str, &[&str]) = match args.split_first() {
        Some((n, rest)) => (*n, rest),
        None => ("odmux", &[]),
    };
    // Refuse a bad command before the guard exists: its drop reconfigures
    // the LED pins and `PA14`, which a refused command must not do.
    const LEGACY: [&str; 4] = ["sweep", "mux", "mask", "muxmask"];
    if !LEGACY.iter().any(|l| name.eq_ignore_ascii_case(l)) {
        if !TESTS.iter().any(|t| t.eq_ignore_ascii_case(name)) {
            return Err(USAGE);
        }
        parse_opts(rest)?;
    }
    let _guard = LedGuard;

    // Legacy visual patterns, kept for bench use. They print `+LED:` lines.
    if name.eq_ignore_ascii_case("sweep") {
        drive(PH, [OZ; 4], [OZ; 3]).await;
        let _ = run_sweep(con).await;
        return Ok(());
    }
    if name.eq_ignore_ascii_case("mux") {
        drive(PH, [OZ; 4], [OZ; 3]).await;
        let _ = run_mux(con).await;
        return Ok(());
    }
    if name.eq_ignore_ascii_case("mask") {
        drive(PH, [OZ; 4], [OZ; 3]).await;
        let _ = run_mask_table(con).await;
        return Ok(());
    }
    if name.eq_ignore_ascii_case("muxmask") {
        drive(PH, [OZ; 4], [OZ; 3]).await;
        let _ = run_mux_mask(con).await;
        return Ok(());
    }

    let Some(test) = TESTS.iter().copied().find(|t| t.eq_ignore_ascii_case(name)) else {
        return Err(USAGE);
    };
    let opts = parse_opts(rest)?;
    let steps = build_steps(test, opts.an);
    let total = match test {
        "odmux" => ODMUX_FRAMES.len(),
        "adc" => 8,
        _ => steps.len(),
    };
    let (hold_default, gap_default) = default_hold_gap(test);
    let hold_ms = opts.hold.unwrap_or(hold_default);
    let gap_ms = opts.gap.unwrap_or(gap_default);

    let mut run = Run {
        con,
        name: test,
        total,
        hold_ms,
        gap_ms,
        manual: opts.manual,
        looping: opts.looping,
        detached: false,
        t0: Instant::now(),
    };
    let begun = emit!(
        run,
        "+LEDTEST: begin test={} steps={} hold={} gap={} power={}",
        test,
        total,
        hold_ms,
        gap_ms,
        opts.power
    );
    if begun.is_ok() {
        let _ = match test {
            "odmux" => run_odmux(&mut run).await,
            "adc" => run_adc(&mut run).await,
            _ => run_steps(&mut run, &steps).await,
        };
    }
    // Release the pins before the footer: it may not go out.
    drop(_guard);
    let _ = emit!(run, "+LEDTEST: end test={}", test);
    Ok(())
}
