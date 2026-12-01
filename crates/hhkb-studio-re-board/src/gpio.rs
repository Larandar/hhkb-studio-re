//! Pins addressed by number at run time, straight on the registers.
//!
//! The prober chooses pins from commands, and the boot-time key check runs
//! before any HAL pin object exists, so neither can use `embassy_stm32::gpio`.
//! Nothing here drives a pin high: a pin is an input with a pull, or an
//! open-drain output held low, which is also all the stock matrix scan does.

use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals::{Moder, Ot, Pupdr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    /// 0 = A, 1 = B, 2 = C, 3 = D, 7 = H.
    pub port: u8,
    pub pin: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pull {
    None,
    Up,
    Down,
}

pub const fn pa(pin: u8) -> Pin {
    Pin { port: 0, pin }
}
pub const fn pb(pin: u8) -> Pin {
    Pin { port: 1, pin }
}
pub const fn pc(pin: u8) -> Pin {
    Pin { port: 2, pin }
}

impl Pin {
    /// Parses `PA0`..`PH15` (case-insensitive). Only pins bonded out on the
    /// LQFP-64 package are accepted.
    pub fn parse(s: &str) -> Option<Pin> {
        let b = s.as_bytes();
        if b.len() < 3 || b.len() > 4 || !b[0].eq_ignore_ascii_case(&b'P') {
            return None;
        }
        let port = match b[1].to_ascii_uppercase() {
            b'A' => 0,
            b'B' => 1,
            b'C' => 2,
            b'D' => 3,
            b'H' => 7,
            _ => return None,
        };
        let pin: u8 = s[2..].parse().ok()?;
        let p = Pin { port, pin };
        p.exists().then_some(p)
    }

    pub fn exists(self) -> bool {
        match self.port {
            0..=2 => self.pin < 16,
            3 => self.pin == 2,
            7 => matches!(self.pin, 0 | 1 | 3),
            _ => false,
        }
    }

    /// Pins the prober must never reconfigure: USB (PA11, PA12), SWD (PA13,
    /// PA14) and the crystal (PH0, PH1).
    pub fn reserved(self) -> bool {
        matches!((self.port, self.pin), (0, 11..=14) | (7, 0 | 1))
    }

    pub fn port_letter(self) -> char {
        (b'A' + self.port) as char
    }

    fn regs(self) -> pac::gpio::Gpio {
        match self.port {
            0 => pac::GPIOA,
            1 => pac::GPIOB,
            2 => pac::GPIOC,
            3 => pac::GPIOD,
            _ => pac::GPIOH,
        }
    }

    pub fn input(self, pull: Pull) {
        let n = self.pin as usize;
        let r = self.regs();
        critical_section(|| {
            r.pupdr().modify(|w| {
                w.set_pupdr(
                    n,
                    match pull {
                        Pull::None => Pupdr::FLOATING,
                        Pull::Up => Pupdr::PULL_UP,
                        Pull::Down => Pupdr::PULL_DOWN,
                    },
                )
            });
            r.moder().modify(|w| w.set_moder(n, Moder::INPUT));
        });
    }

    /// Open-drain output, low. Never sources current.
    pub fn open_drain_low(self) {
        let n = self.pin as usize;
        let r = self.regs();
        critical_section(|| {
            r.bsrr().write(|w| w.set_br(n, true));
            r.otyper().modify(|w| w.set_ot(n, Ot::OPEN_DRAIN));
            r.pupdr().modify(|w| w.set_pupdr(n, Pupdr::FLOATING));
            r.moder().modify(|w| w.set_moder(n, Moder::OUTPUT));
        });
    }

    /// Back to the reset state of an L4 pin: analog, no pull.
    pub fn release(self) {
        let n = self.pin as usize;
        let r = self.regs();
        critical_section(|| {
            r.moder().modify(|w| w.set_moder(n, Moder::ANALOG));
            r.pupdr().modify(|w| w.set_pupdr(n, Pupdr::FLOATING));
        });
    }

    pub fn is_high(self) -> bool {
        (self.regs().idr().read().0 >> self.pin) & 1 != 0
    }
}

fn critical_section<R>(f: impl FnOnce() -> R) -> R {
    cortex_m::interrupt::free(|_| f())
}
