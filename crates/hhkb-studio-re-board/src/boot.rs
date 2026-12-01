//! Reset, and the hand-over to and from PFU's bootloader.
//!
//! Stock, function at 0x0801509c, reached from the VIA command `0B <mode>`:
//!
//! ```text
//! [0x2000FFF8] = 0xAEDEAEDE                      every mode
//! mode 1: [0x2000FFFC] = 0xDEADBEEF              the app's own early init then jumps to the ST ROM
//! mode 2: [0x2000FFFC] = 0x0D15EA5E              PFU's bootloader stays in firmup mode
//!         (stock first sends command 7 to the four pads: only needed to update them)
//! AIRCR = 0x05FA0004 | (AIRCR & 0x700)           SYSRESETREQ
//! ```
//!
//! A second stock routine (0x08017e98) writes only the 0xFFFC word and resets,
//! so that word is very likely the one the bootloader tests. Both are written
//! here, as mode 2 does. Not yet exercised on hardware from a non-PFU image.

use core::ptr::{read_volatile, write_volatile};

use embassy_stm32::pac;

const SOFT_RESET_FLAG: *mut u32 = 0x2000_FFF8 as *mut u32;
const BOOT_MAGIC: *mut u32 = 0x2000_FFFC as *mut u32;
const SOFT_RESET: u32 = 0xAEDE_AEDE;
const STAY_IN_PFU_BOOTLOADER: u32 = 0x0D15_EA5E;

/// Our own word, below the two PFU words and outside the linker's RAM (see
/// `memory.x`). Tells a watchdog reset we caused from one the bootloader may
/// use on purpose when it hands over to a fresh image.
const WATCHDOG_OWNER: *mut u32 = 0x2000_FFF0 as *mut u32;
const WATCHDOG_ARMED: u32 = 0x5747_4421;

/// Reload value for a timeout of about 8 s (LSI 32 kHz / 64 = 500 Hz).
const IWDG_RELOAD: u16 = 3999;

/// Why the chip last reset, from `RCC_CSR`.
#[derive(Clone, Copy)]
pub struct ResetCause {
    pub csr: u32,
    /// The independent watchdog fired while this firmware owned it.
    pub own_watchdog: bool,
}

/// First call in `main`, before `embassy_stm32::init`.
///
/// Starts the watchdog before any code that could hang, re-enables interrupts
/// (masked by the reset hook in `runtime!`), and goes back to the bootloader if the previous run
/// of this firmware was ended by its own watchdog.
pub fn early() -> ResetCause {
    let csr = pac::RCC.csr().read();
    pac::RCC.csr().modify(|w| w.set_rmvf(true));

    let owned = unsafe { read_volatile(WATCHDOG_OWNER) } == WATCHDOG_ARMED;
    let cause = ResetCause {
        csr: csr.0,
        own_watchdog: csr.iwdgrstf() && owned,
    };
    if cause.own_watchdog {
        enter_pfu_bootloader();
    }

    start_watchdog();
    unsafe {
        write_volatile(WATCHDOG_OWNER, WATCHDOG_ARMED);
        cortex_m::interrupt::enable();
    }
    cause
}

fn start_watchdog() {
    let iwdg = pac::IWDG;
    iwdg.kr().write(|w| w.0 = 0xCCCC); // start; the hardware turns LSI on
    iwdg.kr().write(|w| w.0 = 0x5555); // unlock PR and RLR
    iwdg.pr().write(|w| w.0 = 4); // divide by 64
    iwdg.rlr().write(|w| w.set_rl(IWDG_RELOAD));
    // PVU/RVU clear after a few LSI periods. Bounded: a missing LSI must not hang here.
    let mut spins = 0u32;
    while iwdg.sr().read().0 & 0b11 != 0 && spins < 200_000 {
        spins += 1;
    }
    feed_watchdog();
}

pub fn feed_watchdog() {
    pac::IWDG.kr().write(|w| w.0 = 0xAAAA);
}

/// Reset into PFU's HID bootloader, where the vendor firmup protocol can write
/// a new application (stock or custom). Leaves through a power cycle too.
pub fn enter_pfu_bootloader() -> ! {
    cortex_m::interrupt::disable();
    unsafe {
        write_volatile(WATCHDOG_OWNER, 0);
        write_volatile(SOFT_RESET_FLAG, SOFT_RESET);
        write_volatile(BOOT_MAGIC, STAY_IN_PFU_BOOTLOADER);
    }
    cortex_m::peripheral::SCB::sys_reset()
}

/// Plain reset: the bootloader runs, finds no request, starts the application.
pub fn system_reset() -> ! {
    cortex_m::interrupt::disable();
    unsafe {
        write_volatile(WATCHDOG_OWNER, 0);
        write_volatile(SOFT_RESET_FLAG, SOFT_RESET);
        write_volatile(BOOT_MAGIC, 0);
    }
    cortex_m::peripheral::SCB::sys_reset()
}
