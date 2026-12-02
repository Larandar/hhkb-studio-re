//! Bit-banged I2C master on any two pins, for finding the gesture pads.
//!
//! Open-drain only: a line is either released (input, external pull-up) or
//! pulled low. Both commands refuse to start unless both lines idle high
//! against the internal pull-down, which is what a real I2C bus does and an
//! unrelated pin does not.
//!
//! `scan` sends an address with the write bit and stops after the ACK: no
//! data byte ever follows, so nothing is written to any register. `read`
//! clocks bytes out of the device from wherever its pointer is. Writing a
//! register is not implemented on purpose: the pads appear to have one that
//! switches them into their bootloader.
//!
//! [`PadBus`] is the separate, write-capable bus for the pad bootloader
//! commands: it never abandons a transfer on a stretched clock.

use core::fmt::Write as _;

use crate::console::{Console, LINE_TIMEOUT};
use crate::gpio::{Pin, Pull};
use crate::lease::{self, ConsoleBusy, Denied};
use crate::out;
use crate::shell::{Reply, parse_hex};
use embassy_futures::select::{Either, select};
use embassy_futures::yield_now;
use embassy_time::{Duration, Instant, Timer, with_timeout};

struct Bus {
    sda: Pin,
    scl: Pin,
    /// Console-busy interlock, taken in [`begin`] right after the lease check.
    /// Declared after the pins and dropped after `Drop for Bus` has released
    /// them, so RMK cannot re-attach while `PB8`/`PB9` are still driven.
    busy: Option<ConsoleBusy>,
}

impl Drop for Bus {
    /// Release the pins on every exit path, including a dropped future, but
    /// only when this command actually took the bus. A command refused before
    /// [`begin`] succeeded (no lease, bad arguments) must not touch `PB8`/`PB9`:
    /// on hardware (2026-12-01) a refused `AT+WRRD` parked the pins in analog
    /// under RMK's attached pad task, and every pad read then timed out.
    fn drop(&mut self) {
        if self.busy.is_some() {
            self.done();
        }
    }
}

/// Added to every command's time budget so one full stretch fits inside it.
const STRETCH_BUDGET_MS: u64 = 1200;

/// ~10 us half-period at 16 MHz MSI (~50 kHz SCL).
/// Uses a cycle delay instead of `Timer::after` because the 32,768 Hz
/// embassy-time tick rounds sub-millisecond waits up to ~2 ms.
fn half() {
    cortex_m::asm::delay(160);
}

impl Bus {
    /// Let a line float up on the external pull-up.
    fn release(p: Pin) {
        p.input(Pull::None);
    }

    /// Releases SCL and waits for a stretching device, for up to
    /// `STRETCH_LIMIT`. A sleeping pad holds SCL from its address byte until
    /// its next wake (up to about 180 ms, 470 ms in one state); carrying on
    /// while it still stretches abandons the transfer, which can leave the
    /// pad holding SCL until power is removed. `false` if SCL is still low
    /// at the limit.
    async fn wait_scl(&self) -> bool {
        Self::release(self.scl);
        half();
        if self.scl.is_high() {
            return true;
        }
        let deadline = Instant::now() + STRETCH_LIMIT;
        while Instant::now() < deadline {
            for _ in 0..100 {
                half();
                if self.scl.is_high() {
                    return true;
                }
            }
            yield_now().await;
        }
        false
    }

    /// [`Self::wait_scl`] for the transfer primitives. If SCL is still held
    /// at the limit the transfer cannot go on: clocking further bits against
    /// a held clock would print shifted data as if it were good. Both lines
    /// are released and this never returns; every caller runs under
    /// `with_timeout(t_op, ..)`, which then reports a bus timeout.
    async fn scl_high(&self) {
        if !self.wait_scl().await {
            Self::release(self.sda);
            core::future::pending::<()>().await;
        }
    }

    /// End a transfer that was cut short: release both lines, wait for SCL,
    /// clock a device that is still driving SDA through the rest of its byte
    /// (up to nine clocks), and send STOP. If SCL stays held, or SDA stays
    /// low, the lines are left released and the next command's idle check
    /// reports it.
    async fn finish(&self) {
        Self::release(self.sda);
        if !self.wait_scl().await {
            return;
        }
        for _ in 0..9 {
            if self.sda.is_high() {
                break;
            }
            self.scl.open_drain_low();
            half();
            if !self.wait_scl().await {
                return;
            }
            half();
        }
        if self.sda.is_high() {
            // STOP, without `scl_high`: this runs outside `with_timeout`
            // and must return even if SCL is pulled low again.
            self.sda.open_drain_low();
            half();
            let risen = self.wait_scl().await;
            Self::release(self.sda);
            if risen {
                half();
            }
        }
    }

    async fn start(&self) {
        Self::release(self.sda);
        self.scl_high().await;
        self.sda.open_drain_low();
        half();
        self.scl.open_drain_low();
        half();
    }

    async fn stop(&self) {
        self.sda.open_drain_low();
        half();
        self.scl_high().await;
        Self::release(self.sda);
        half();
    }

    async fn write_bit(&self, bit: bool) {
        if bit {
            Self::release(self.sda)
        } else {
            self.sda.open_drain_low()
        }
        half();
        self.scl_high().await;
        self.scl.open_drain_low();
    }

    async fn read_bit(&self) -> bool {
        Self::release(self.sda);
        half();
        self.scl_high().await;
        let bit = self.sda.is_high();
        self.scl.open_drain_low();
        bit
    }

    /// Returns true when the device acknowledged.
    async fn write_byte(&self, byte: u8) -> bool {
        for i in (0..8).rev() {
            self.write_bit(byte >> i & 1 != 0).await;
        }
        !self.read_bit().await
    }

    async fn read_byte(&self, ack: bool) -> u8 {
        let mut byte = 0;
        for _ in 0..8 {
            byte = byte << 1 | self.read_bit().await as u8;
        }
        self.write_bit(!ack).await;
        byte
    }

    async fn idles_high(&self) -> bool {
        self.sda.input(Pull::Down);
        self.scl.input(Pull::Down);
        Timer::after(Duration::from_millis(2)).await;
        self.sda.is_high() && self.scl.is_high()
    }

    /// Both pins back to their reset state: analog, no pull.
    fn done(&self) {
        self.sda.release();
        self.scl.release();
    }
}

fn parse_bus(sda: Option<&str>, scl: Option<&str>) -> Option<Bus> {
    let sda = Pin::parse(sda?)?;
    let scl = Pin::parse(scl?)?;
    (sda != scl && !sda.reserved() && !scl.reserved()).then_some(Bus {
        sda,
        scl,
        busy: None,
    })
}

fn parse_u8_hex(s: Option<&str>) -> Option<u8> {
    parse_hex(s).and_then(|v| u8::try_from(v).ok())
}

/// AT+I2CLEASE=<ms>: take the pad bus for a bounded window (ms decimal, 0
/// releases). Every bus command needs a live lease covering its worst case.
pub async fn lease_cmd(con: &mut Console<'_>, ms: Option<&str>) -> Reply {
    let Some(ms) = ms.and_then(|s| s.parse::<u32>().ok()) else {
        return Err("usage: AT+I2CLEASE=<ms>  (decimal; 0 releases)");
    };
    let rem = lease::acquire_and_wait(ms).await?;
    out!(con, "+LEASE: granted_ms={}", rem.as_millis());
    Ok(())
}

/// Refuse a bus command unless the lease covers its worst case `t_op`.
async fn claim(con: &mut Console<'_>, t_op: Duration) -> Reply {
    match lease::require(t_op) {
        Ok(()) => Ok(()),
        Err(Denied::NoLease) => Err("no I2C lease (AT+I2CLEASE=<ms> first)"),
        Err(Denied::TooShort { need, have }) => {
            out!(
                con,
                "+LEASE: need_ms={} have_ms={}",
                need.as_millis(),
                have.as_millis()
            );
            Err("lease too short")
        }
    }
}

/// Claim the lease for `t_op`, then hold the console-busy interlock for the
/// rest of the command and check that both lines idle high. On failure the
/// lines are released again. The interlock is taken before any pin is driven
/// and is released only when `bus` drops.
async fn begin(
    con: &mut Console<'_>,
    bus: &mut Bus,
    t_op: Duration,
    idle_err: &'static str,
) -> Reply {
    // An image that owns the pad bus (RMK) also owns the other pins: its
    // console may bit-bang the pad bus and nothing else.
    if lease::has_owner() && !(bus.sda == PAD_SDA && bus.scl == PAD_SCL) {
        return Err("this image allows only PB9,PB8");
    }
    claim(con, t_op).await?;
    bus.busy = Some(lease::console_busy_guard());
    if !bus.idles_high().await {
        bus.done();
        return Err(idle_err);
    }
    Ok(())
}

/// AT+SCAN=<sda>,<scl>: address-only probe of 0x08..0x77.
pub async fn scan(con: &mut Console<'_>, sda: Option<&str>, scl: Option<&str>) -> Reply {
    // One stretch per pad: all four may be asleep and each holds `SCL`
    // at its own address until its next wake.
    const T_OP: Duration = Duration::from_millis(250 + 4 * STRETCH_BUDGET_MS);
    let Some(mut bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+SCAN=<sda>,<scl>  (pins like PB7)");
    };
    begin(
        con,
        &mut bus,
        T_OP,
        "both lines must idle high (no external pull-ups seen)",
    )
    .await?;
    let outcome = with_timeout(T_OP, scan_bus(con, &bus)).await;
    if outcome.is_err() {
        bus.finish().await;
    }
    bus.done();
    let found = outcome.map_err(|_| "bus timeout")?;
    out!(con, "+SCAN: count={}", found);
    Ok(())
}

async fn scan_bus(con: &mut Console<'_>, bus: &Bus) -> u32 {
    let mut found = 0;
    for addr in 0x08u8..0x78 {
        bus.start().await;
        let ack = bus.write_byte(addr << 1).await;
        bus.stop().await;
        if ack {
            found += 1;
            out!(con, "+I2C: addr=0x{:02x}", addr);
        }
        yield_now().await;
    }
    found
}

/// AT+READ=<sda>,<scl>,<addr>,<n>: read n bytes (<=32) from the device pointer.
pub async fn read(
    con: &mut Console<'_>,
    sda: Option<&str>,
    scl: Option<&str>,
    addr: Option<&str>,
    n: Option<&str>,
) -> Reply {
    let Some(mut bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+READ=<sda>,<scl>,<addr>,<n>  (pins like PB7)");
    };
    let (Some(addr), Some(n)) = (parse_u8_hex(addr), parse_u8_hex(n).map(usize::from)) else {
        return Err("usage: AT+READ=<sda>,<scl>,<addr>,<n>  (addr<80, n 1..32, hex)");
    };
    if addr >= 0x80 || !(1..=32).contains(&n) {
        return Err("addr<80, n 1..32");
    }
    let t_op = Duration::from_millis(5 + 2 * n as u64 + STRETCH_BUDGET_MS);
    begin(con, &mut bus, t_op, "both lines must idle high").await?;
    let outcome = with_timeout(t_op, read_bus(con, &bus, addr, n)).await;
    if outcome.is_err() {
        bus.finish().await;
    }
    bus.done();
    outcome.map_err(|_| "bus timeout")?
}

async fn read_bus(con: &mut Console<'_>, bus: &Bus, addr: u8, n: usize) -> Reply {
    bus.start().await;
    let acked = bus.write_byte(addr << 1 | 1).await;
    if !acked {
        bus.stop().await;
        return Err("no ack");
    }
    let mut s: heapless::String<128> = heapless::String::new();
    let _ = write!(s, "+DATA: addr=0x{:02x} data=", addr);
    for i in 0..n {
        let _ = write!(s, "{:02x}", bus.read_byte(i + 1 < n).await);
        yield_now().await;
    }
    bus.stop().await;
    con.line(&s).await;
    Ok(())
}

/// AT+I2CWATCH=<sda>,<scl>,<addr>,<n>[,<ms>]: poll blind reads every `ms`
/// (decimal, default 10) and emit `+DATA` only when the payload changes.
/// Stops cleanly on any RX byte or when the I2C lease expires.
pub async fn watch(
    con: &mut Console<'_>,
    sda: Option<&str>,
    scl: Option<&str>,
    addr: Option<&str>,
    n: Option<&str>,
    period_ms: Option<&str>,
) -> Reply {
    let Some(mut bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+I2CWATCH=<sda>,<scl>,<addr>,<n>[,<ms>]");
    };
    let (Some(addr), Some(n)) = (parse_u8_hex(addr), parse_u8_hex(n).map(usize::from)) else {
        return Err("usage: AT+I2CWATCH=<sda>,<scl>,<addr>,<n>[,<ms>]  (addr<80, n 1..32, hex)");
    };
    if addr >= 0x80 || !(1..=32).contains(&n) {
        return Err("addr<80, n 1..32");
    }
    let period = match period_ms {
        Some(s) => match s.parse::<u64>() {
            Ok(v) if (1..=1000).contains(&v) => Duration::from_millis(v),
            _ => return Err("ms must be decimal 1..1000"),
        },
        None => Duration::from_millis(10),
    };
    let t_op = Duration::from_millis(5 + 2 * n as u64 + STRETCH_BUDGET_MS);
    begin(con, &mut bus, t_op, "both lines must idle high").await?;

    let start = Instant::now();
    let mut prev = [0u8; 32];
    // 0 = none, 1 = data, 2 = nack, 3 = timeout
    let mut prev_state: u8 = 0;

    loop {
        if lease::require(t_op).is_err() {
            out!(con, "+I2CWATCH: reason=lease_expired");
            break;
        }
        let mut buf = [0u8; 32];
        let outcome = with_timeout(t_op, read_into(&bus, addr, &mut buf[..n])).await;
        if outcome.is_err() {
            bus.finish().await;
        }
        let elapsed = start.elapsed().as_millis();
        match outcome {
            Ok(true) => {
                if prev_state != 1 || prev[..n] != buf[..n] {
                    let mut s: heapless::String<128> = heapless::String::new();
                    let _ = write!(s, "+DATA: ms={} addr=0x{:02x} data=", elapsed, addr);
                    for &b in &buf[..n] {
                        let _ = write!(s, "{:02x}", b);
                    }
                    // Remember the value only once the host has it, so a
                    // line the host did not take is sent again next pass.
                    if con.try_line(&s, LINE_TIMEOUT).await {
                        prev[..n].copy_from_slice(&buf[..n]);
                        prev_state = 1;
                    }
                }
            }
            Ok(false) => {
                if prev_state != 2 {
                    prev_state = 2;
                    out!(con, "+NACK: ms={} addr=0x{:02x}", elapsed, addr);
                }
            }
            Err(_) => {
                Bus::release(bus.sda);
                Bus::release(bus.scl);
                if prev_state != 3 {
                    prev_state = 3;
                    out!(con, "+TIMEOUT: ms={} addr=0x{:02x}", elapsed, addr);
                }
            }
        }
        if let Either::First(_) = select(con.read_byte(), Timer::after(period)).await {
            break;
        }
    }

    bus.done();
    Ok(())
}

async fn read_into(bus: &Bus, addr: u8, out_buf: &mut [u8]) -> bool {
    bus.start().await;
    if !bus.write_byte(addr << 1 | 1).await {
        bus.stop().await;
        return false;
    }
    let last = out_buf.len();
    for (i, slot) in out_buf.iter_mut().enumerate() {
        *slot = bus.read_byte(i + 1 < last).await;
        yield_now().await;
    }
    bus.stop().await;
    true
}

/// AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>: 1-byte register select + repeated-START
/// read of n bytes (<=32). Writes only the register pointer, never register data.
pub async fn wrrd(
    con: &mut Console<'_>,
    sda: Option<&str>,
    scl: Option<&str>,
    addr: Option<&str>,
    reg: Option<&str>,
    n: Option<&str>,
) -> Reply {
    let Some(mut bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>");
    };
    let (Some(addr), Some(reg), Some(n)) = (
        parse_u8_hex(addr),
        parse_u8_hex(reg),
        parse_u8_hex(n).map(usize::from),
    ) else {
        return Err("usage: AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>  (hex; addr<80, n 1..32)");
    };
    if addr >= 0x80 || !(1..=32).contains(&n) {
        return Err("addr<80, n 1..32");
    }
    let t_op = Duration::from_millis(9 + 2 * n as u64 + STRETCH_BUDGET_MS);
    begin(con, &mut bus, t_op, "both lines must idle high").await?;
    let mut buf = [0u8; 32];
    let outcome = with_timeout(t_op, read_reg_into(&bus, addr, reg, &mut buf[..n])).await;
    if outcome.is_err() {
        bus.finish().await;
    }
    bus.done();
    match outcome {
        Ok(true) => {
            let mut s: heapless::String<128> = heapless::String::new();
            let _ = write!(s, "+DATA: addr=0x{:02x} reg=0x{:02x} data=", addr, reg);
            for &b in &buf[..n] {
                let _ = write!(s, "{:02x}", b);
            }
            con.line(&s).await;
            Ok(())
        }
        Ok(false) => Err("no ack"),
        Err(_) => Err("bus timeout"),
    }
}

/// AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]: poll `WRRD` every `ms`
/// (decimal, default 10) and emit `+DATA` only when the payload changes.
/// Keeps polling across sleep NACKs/timeouts until RX byte or lease expiry.
pub async fn reg_watch(
    con: &mut Console<'_>,
    sda: Option<&str>,
    scl: Option<&str>,
    addr: Option<&str>,
    reg: Option<&str>,
    n: Option<&str>,
    period_ms: Option<&str>,
) -> Reply {
    let Some(mut bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]");
    };
    let (Some(addr), Some(reg), Some(n)) = (
        parse_u8_hex(addr),
        parse_u8_hex(reg),
        parse_u8_hex(n).map(usize::from),
    ) else {
        return Err("usage: AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]  (hex; addr<80, n 1..32)");
    };
    if addr >= 0x80 || !(1..=32).contains(&n) {
        return Err("addr<80, n 1..32");
    }
    let period = match period_ms {
        Some(s) => match s.parse::<u64>() {
            Ok(v) if (1..=1000).contains(&v) => Duration::from_millis(v),
            _ => return Err("ms must be decimal 1..1000"),
        },
        None => Duration::from_millis(10),
    };
    let t_op = Duration::from_millis(9 + 2 * n as u64 + STRETCH_BUDGET_MS);
    begin(con, &mut bus, t_op, "both lines must idle high").await?;

    let start = Instant::now();
    let mut prev = [0u8; 32];
    let mut prev_state: u8 = 0;

    loop {
        if lease::require(t_op).is_err() {
            out!(con, "+REGWATCH: reason=lease_expired");
            break;
        }
        let mut buf = [0u8; 32];
        let outcome = with_timeout(t_op, read_reg_into(&bus, addr, reg, &mut buf[..n])).await;
        if outcome.is_err() {
            bus.finish().await;
        }
        let elapsed = start.elapsed().as_millis();
        match outcome {
            Ok(true) => {
                if prev_state != 1 || prev[..n] != buf[..n] {
                    let mut s: heapless::String<128> = heapless::String::new();
                    let _ = write!(
                        s,
                        "+DATA: ms={} addr=0x{:02x} reg=0x{:02x} data=",
                        elapsed, addr, reg
                    );
                    for &b in &buf[..n] {
                        let _ = write!(s, "{:02x}", b);
                    }
                    // Remember the value only once the host has it, so a
                    // line the host did not take is sent again next pass.
                    if con.try_line(&s, LINE_TIMEOUT).await {
                        prev[..n].copy_from_slice(&buf[..n]);
                        prev_state = 1;
                    }
                }
            }
            Ok(false) => {
                if prev_state != 2 {
                    prev_state = 2;
                    out!(con, "+NACK: ms={} addr=0x{:02x} reg=0x{:02x}", elapsed, addr, reg);
                }
            }
            Err(_) => {
                Bus::release(bus.sda);
                Bus::release(bus.scl);
                if prev_state != 3 {
                    prev_state = 3;
                    out!(con, "+TIMEOUT: ms={} addr=0x{:02x} reg=0x{:02x}", elapsed, addr, reg);
                }
            }
        }
        if let Either::First(_) = select(con.read_byte(), Timer::after(period)).await {
            break;
        }
    }

    bus.done();
    Ok(())
}

async fn read_reg_into(bus: &Bus, addr: u8, reg: u8, out_buf: &mut [u8]) -> bool {
    bus.start().await;
    if !bus.write_byte(addr << 1).await {
        bus.stop().await;
        return false;
    }
    if !bus.write_byte(reg).await {
        bus.stop().await;
        return false;
    }
    bus.start().await;
    if !bus.write_byte(addr << 1 | 1).await {
        bus.stop().await;
        return false;
    }
    let last = out_buf.len();
    for (i, slot) in out_buf.iter_mut().enumerate() {
        *slot = bus.read_byte(i + 1 < last).await;
        yield_now().await;
    }
    bus.stop().await;
    true
}

// ---------------------------------------------------------------------------
// PadBus: patient master for the pad bootloader commands.
//
// Unlike `Bus`, nothing here is wrapped in `with_timeout`: a pad that is
// asleep stretches SCL until its next wake and abandoning the transfer can
// leave it holding SCL low until power is removed (docs/touchpad-protocol.md,
// master rules). Every SCL release waits up to `STRETCH_LIMIT`; past that both
// lines are released and the transfer is reported as `Stuck`, never driven
// again. Every other path ends with a STOP.
// ---------------------------------------------------------------------------

/// Pad bus data line (I2C1 SDA).
pub const PAD_SDA: Pin = Pin { port: 1, pin: 9 };
/// Pad bus clock line (I2C1 SCL).
pub const PAD_SCL: Pin = Pin { port: 1, pin: 8 };
/// Longest wait for SCL to rise after each release.
pub const STRETCH_LIMIT: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadBusError {
    /// The address byte was not acknowledged; nothing was transferred.
    NoAck,
    /// The read address after a repeated START was not acknowledged. The
    /// write bytes before it did go out, so the transfer must not simply be
    /// repeated.
    ReadNoAck,
    /// A data byte was not acknowledged.
    DataNack,
    /// SCL (or SDA at START) stayed low; both lines were released.
    Stuck,
}

impl PadBusError {
    pub const fn message(self) -> &'static str {
        match self {
            Self::NoAck => "no ack",
            Self::ReadNoAck => "no ack on read address",
            Self::DataNack => "data nack",
            Self::Stuck => "scl stuck low",
        }
    }
}

/// The pad bus, held for one console command. Dropping it releases the lines
/// and the console-busy interlock through `Bus`'s `Drop`.
pub struct PadBus {
    bus: Bus,
}

impl PadBus {
    /// Lease check for `t_op`, busy interlock, both lines idle high.
    pub async fn take(con: &mut Console<'_>, t_op: Duration) -> Result<PadBus, &'static str> {
        let mut bus = Bus {
            sda: PAD_SDA,
            scl: PAD_SCL,
            busy: None,
        };
        begin(con, &mut bus, t_op, "both lines must idle high").await?;
        Ok(PadBus { bus })
    }

    /// START, address+W, `bytes`, STOP.
    pub async fn write(&mut self, addr: u8, bytes: &[u8]) -> Result<(), PadBusError> {
        self.start(true).await?;
        self.address(addr << 1).await?;
        self.send(bytes).await?;
        self.stop().await
    }

    /// START, address+W, `wr`, repeated START, address+R, `rd.len()` bytes, STOP.
    pub async fn write_read(
        &mut self,
        addr: u8,
        wr: &[u8],
        rd: &mut [u8],
    ) -> Result<(), PadBusError> {
        self.start(true).await?;
        self.address(addr << 1).await?;
        self.send(wr).await?;
        self.start(false).await?;
        self.address(addr << 1 | 1).await.map_err(|e| match e {
            PadBusError::NoAck => PadBusError::ReadNoAck,
            other => other,
        })?;
        let last = rd.len();
        for (i, slot) in rd.iter_mut().enumerate() {
            *slot = self.read_byte(i + 1 < last).await?;
            yield_now().await;
        }
        self.stop().await
    }

    /// Releases both lines for good and reports `Stuck`.
    fn abort(&self) -> PadBusError {
        Bus::release(self.bus.sda);
        Bus::release(self.bus.scl);
        PadBusError::Stuck
    }

    /// Releases SCL and waits for it to rise, up to `STRETCH_LIMIT`.
    async fn scl_high(&self) -> Result<(), PadBusError> {
        Bus::release(self.bus.scl);
        half();
        let t0 = Instant::now();
        let mut polls = 0u8;
        while !self.bus.scl.is_high() {
            if t0.elapsed() >= STRETCH_LIMIT {
                return Err(self.abort());
            }
            half();
            polls += 1;
            if polls >= 100 {
                polls = 0;
                yield_now().await;
            }
        }
        Ok(())
    }

    /// START, or a repeated START when `first` is false. A first START needs
    /// SDA high: a pad that was cut off mid-byte is clocked free (up to nine
    /// patient clocks) and given a STOP before the real START.
    async fn start(&self, first: bool) -> Result<(), PadBusError> {
        Bus::release(self.bus.sda);
        half();
        self.scl_high().await?;
        if !self.bus.sda.is_high() {
            if !first {
                return Err(self.abort());
            }
            for _ in 0..9 {
                self.bus.scl.open_drain_low();
                half();
                self.scl_high().await?;
                half();
                if self.bus.sda.is_high() {
                    break;
                }
            }
            if !self.bus.sda.is_high() {
                return Err(self.abort());
            }
            self.bus.sda.open_drain_low();
            half();
            Bus::release(self.bus.sda);
            half();
        }
        self.bus.sda.open_drain_low();
        half();
        self.bus.scl.open_drain_low();
        half();
        Ok(())
    }

    async fn stop(&self) -> Result<(), PadBusError> {
        self.bus.sda.open_drain_low();
        half();
        self.scl_high().await?;
        Bus::release(self.bus.sda);
        half();
        Ok(())
    }

    async fn write_bit(&self, bit: bool) -> Result<(), PadBusError> {
        if bit {
            Bus::release(self.bus.sda)
        } else {
            self.bus.sda.open_drain_low()
        }
        half();
        self.scl_high().await?;
        self.bus.scl.open_drain_low();
        Ok(())
    }

    async fn read_bit(&self) -> Result<bool, PadBusError> {
        Bus::release(self.bus.sda);
        half();
        self.scl_high().await?;
        let bit = self.bus.sda.is_high();
        self.bus.scl.open_drain_low();
        Ok(bit)
    }

    /// Returns true when the byte was acknowledged.
    async fn write_byte(&self, byte: u8) -> Result<bool, PadBusError> {
        for i in (0..8).rev() {
            self.write_bit(byte >> i & 1 != 0).await?;
        }
        Ok(!self.read_bit().await?)
    }

    async fn read_byte(&self, ack: bool) -> Result<u8, PadBusError> {
        let mut byte = 0;
        for _ in 0..8 {
            byte = byte << 1 | self.read_bit().await? as u8;
        }
        self.write_bit(!ack).await?;
        Ok(byte)
    }

    /// Address byte; on NACK, STOP and `NoAck`.
    async fn address(&self, byte: u8) -> Result<(), PadBusError> {
        if self.write_byte(byte).await? {
            return Ok(());
        }
        self.stop().await?;
        Err(PadBusError::NoAck)
    }

    /// Data bytes; on NACK, STOP and `DataNack`.
    async fn send(&self, bytes: &[u8]) -> Result<(), PadBusError> {
        for &b in bytes {
            if !self.write_byte(b).await? {
                self.stop().await?;
                return Err(PadBusError::DataNack);
            }
            yield_now().await;
        }
        Ok(())
    }
}
