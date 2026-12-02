//! Pure decision logic of the `minimal` first-test image (host-testable).
//!
//! The minimal image answers I2C and nothing else: no CSD, no scanning, no INT, no deep
//! sleep. It has two ways back to the bootloader: reg `0x04` = `0xAA` (after the transfer's
//! STOP) and INT (P3.2) held low by the STM32 for `PIN_ESCAPE_SAMPLES` consecutive samples.

use crate::config::EzI2cRegs;

/// Consecutive low samples of P3.2 that count as the pin escape. About 0.7 s at the
/// assumed timing. Neither the clock nor the loop cost is measured, so the host holds
/// the line for 10 s: the escape still fires if the real timing is ten times slower.
pub const PIN_ESCAPE_SAMPLES: u16 = 100;
/// Busy-wait loop iterations between samples (roughly 7 ms each at 16 MHz HFCLK).
pub const SAMPLE_CYCLES: u32 = 16_000;
/// Identity regs `0x0E` / `0x0F` of the minimal image.
pub const MINIMAL_KIND: u8 = 0x01;
pub const MINIMAL_REV: u8 = 0x01;

/// Debounce of the INT-low escape.
pub struct PinEscape {
    low: u16,
}

impl PinEscape {
    pub const fn new() -> Self {
        Self { low: 0 }
    }

    /// Feed one sample; true once `PIN_ESCAPE_SAMPLES` consecutive lows were seen.
    pub fn sample(&mut self, int_low: bool) -> bool {
        if int_low {
            self.low = self.low.saturating_add(1);
        } else {
            self.low = 0;
        }
        self.low >= PIN_ESCAPE_SAMPLES
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Stay,
    EnterBootloader,
}

/// Enter the bootloader iff reg 0x04 requested it and no transfer is in flight, or the pin
/// escape fired. Reg 0x07 is ignored entirely.
pub fn decide(regs: &EzI2cRegs, scb_busy: bool, pin_escape: bool) -> Action {
    if (regs.bootloader_requested && !scb_busy) || pin_escape {
        Action::EnterBootloader
    } else {
        Action::Stay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_hatch_waits_for_stop() {
        let mut regs = EzI2cRegs::new(0x22, 0x0100, 0);
        regs.reg_ptr = 0x04;
        regs.write_byte(0xAA);
        assert_eq!(decide(&regs, true, false), Action::Stay);
        assert_eq!(decide(&regs, false, false), Action::EnterBootloader);
    }

    #[test]
    fn pin_escape_debounce() {
        let mut p = PinEscape::new();
        for _ in 0..PIN_ESCAPE_SAMPLES - 1 {
            assert!(!p.sample(true));
        }
        assert!(p.sample(true));
        let mut p = PinEscape::new();
        for _ in 0..PIN_ESCAPE_SAMPLES - 1 {
            p.sample(true);
        }
        assert!(!p.sample(false));
        assert!(!p.sample(true));
        assert_eq!(
            decide(&EzI2cRegs::new(0x22, 0x0100, 0), true, true),
            Action::EnterBootloader
        );
    }
}
