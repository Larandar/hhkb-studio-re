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

use core::fmt::Write as _;

use crate::console::Console;
use crate::gpio::{Pin, Pull};
use crate::lease::{self, Denied};
use crate::out;
use crate::shell::{Reply, parse_hex};
use embassy_time::{Duration, Timer, with_timeout};

struct Bus {
    sda: Pin,
    scl: Pin,
}

async fn half() {
    Timer::after(Duration::from_micros(40)).await;
}

impl Bus {
    /// Let a line float up on the external pull-up.
    fn release(p: Pin) {
        p.input(Pull::None);
    }

    /// Releases SCL and waits for a stretching device, at most 10 ms.
    async fn scl_high(&self) {
        Self::release(self.scl);
        for _ in 0..250 {
            half().await;
            if self.scl.is_high() {
                return;
            }
        }
    }

    async fn start(&self) {
        Self::release(self.sda);
        self.scl_high().await;
        self.sda.open_drain_low();
        half().await;
        self.scl.open_drain_low();
        half().await;
    }

    async fn stop(&self) {
        self.sda.open_drain_low();
        half().await;
        self.scl_high().await;
        Self::release(self.sda);
        half().await;
    }

    async fn write_bit(&self, bit: bool) {
        if bit {
            Self::release(self.sda)
        } else {
            self.sda.open_drain_low()
        }
        half().await;
        self.scl_high().await;
        self.scl.open_drain_low();
    }

    async fn read_bit(&self) -> bool {
        Self::release(self.sda);
        half().await;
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
    (sda != scl && !sda.reserved() && !scl.reserved()).then_some(Bus { sda, scl })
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
    let rem = lease::acquire(ms);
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

/// Claim the lease for `t_op`, then check that both lines idle high. On
/// failure the lines are released again.
async fn begin(con: &mut Console<'_>, bus: &Bus, t_op: Duration, idle_err: &'static str) -> Reply {
    claim(con, t_op).await?;
    if !bus.idles_high().await {
        bus.done();
        return Err(idle_err);
    }
    Ok(())
}

/// AT+SCAN=<sda>,<scl>: address-only probe of 0x08..0x77.
pub async fn scan(con: &mut Console<'_>, sda: Option<&str>, scl: Option<&str>) -> Reply {
    const T_OP: Duration = Duration::from_millis(250);
    let Some(bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+SCAN=<sda>,<scl>  (pins like PB7)");
    };
    begin(
        con,
        &bus,
        T_OP,
        "both lines must idle high (no external pull-ups seen)",
    )
    .await?;
    let outcome = with_timeout(T_OP, scan_bus(con, &bus)).await;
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
    let Some(bus) = parse_bus(sda, scl) else {
        return Err("usage: AT+READ=<sda>,<scl>,<addr>,<n>  (pins like PB7)");
    };
    let (Some(addr), Some(n)) = (parse_u8_hex(addr), parse_u8_hex(n).map(usize::from)) else {
        return Err("usage: AT+READ=<sda>,<scl>,<addr>,<n>  (addr<80, n 1..32, hex)");
    };
    if addr >= 0x80 || !(1..=32).contains(&n) {
        return Err("addr<80, n 1..32");
    }
    let t_op = Duration::from_millis(5 + 2 * n as u64);
    begin(con, &bus, t_op, "both lines must idle high").await?;
    let outcome = with_timeout(t_op, read_bus(con, &bus, addr, n)).await;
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
    }
    bus.stop().await;
    con.line(&s).await;
    Ok(())
}
