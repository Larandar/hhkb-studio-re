//! Bare-metal PSoC 4000 `SRSSLT` (`0x4003_0000`) WDT & DeepSleep driver.
//!
//! Hardware notes:
//! - `SRSSLT` base `0x4003_0000` and WDT IRQ 4 are verified from `out/tp4.cyacd`.
//! - ILO is taken as 40 kHz (see `ILO_NOMINAL_HZ`); `VERIFY-HW` exact `WDT_MATCH`
//!   scaling and DeepSleep entry on a spare pad.

#[cfg(target_arch = "arm")]
use crate::regs::cm0;
use crate::regs::{read_vol, srsslt, write_vol};

/// ILO clock frequency in Hz assumed for `WDT_MATCH` scaling: the stock assumption
/// (measured ~43 kHz on one pad; the datasheet allows 20..80 kHz).
const ILO_NOMINAL_HZ: u32 = 40_000;

/// Disable WDT reset and enable WDT match interrupt (IRQ 4).
///
/// # Safety
/// Writes directly to `SRSSLT` MMIO registers.
pub unsafe fn init() {
    // Unlock / disable WDT reset (leaves WDT counter running as a DeepSleep wake timer).
    // VERIFY-HW: confirm WDT_DISABLE_KEY behavior on CY8C4014LQI-422.
    write_vol(srsslt::WDT_DISABLE_KEY, srsslt::WDT_KEY_DISABLE);
    write_vol(srsslt::SRSS_INTR, srsslt::INTR_WDT_MATCH);
    let mask = read_vol(srsslt::SRSS_INTR_MASK);
    write_vol(srsslt::SRSS_INTR_MASK, mask | srsslt::INTR_WDT_MATCH);
}

/// Schedule the next WDT wake interrupt one `period_hz` period after the last one.
///
/// # Safety
/// Writes directly to `SRSSLT.WDT_MATCH`.
pub unsafe fn arm_next_wake_hz(period_hz: u8) {
    let hz = (period_hz as u32).max(1);
    let delta = (ILO_NOMINAL_HZ / hz).clamp(16, 0xFFFF);
    let now = read_vol(srsslt::WDT_COUNTER) & 0xFFFF;
    // Count from the previous match, not from now: the caller arms after its
    // scan, and counting from now would add the scan time to every period.
    // If that point is already past or too close to hit (a long scan, the
    // first call, a slower rate), count from now.
    let prev = read_vol(srsslt::WDT_MATCH) & 0xFFFF;
    let mut next = prev.wrapping_add(delta) & 0xFFFF;
    let ahead = next.wrapping_sub(now) & 0xFFFF;
    if ahead < 16 || ahead > delta {
        next = now.wrapping_add(delta) & 0xFFFF;
    }
    write_vol(srsslt::WDT_MATCH, next);
}

/// Clear the WDT match interrupt flag inside IRQ 4.
///
/// # Safety
/// Writes directly to `SRSSLT.SRSS_INTR`.
pub unsafe fn clear_irq() {
    write_vol(srsslt::SRSS_INTR, srsslt::INTR_WDT_MATCH);
}

/// Enter Cortex-M0 DeepSleep (`SCB.SCR.SLEEPDEEP = 1` + `wfi`), waking on
/// the `WDT` tick (IRQ 4). An I2C address match does not wake the core:
/// `INTR_I2C_EC_MASK` stays 0, as in stock, so the pad stretches `SCL` until
/// the next tick.
///
/// # Safety
/// Executes `wfi` with `SLEEPDEEP` enabled.
#[cfg(target_arch = "arm")]
pub unsafe fn enter_deepsleep() {
    let scr = read_vol(cm0::SCB_SCR);
    write_vol(cm0::SCB_SCR, scr | cm0::SCR_SLEEPDEEP);
    core::arch::asm!("dsb", "wfi", options(nomem, nostack));
    write_vol(cm0::SCB_SCR, scr & !cm0::SCR_SLEEPDEEP);
}

#[cfg(not(target_arch = "arm"))]
pub unsafe fn enter_deepsleep() {}
