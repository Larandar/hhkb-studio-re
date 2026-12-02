//! Bare-metal PSoC 4000 `CSD` (`0x4008_0000`) CapSense Sigma-Delta scanner.
//!
//! Hardware notes:
//! - `CSD` base `0x4008_0000` and IRQ 7 are verified from `out/tp4.cyacd`.
//! - `Cmod` is connected on `P0.4` (24-pin QFN CY8C4014LQI-422).
//! - `CSD_CONFIG`, `CSD_IDAC`, `CSD_STATUS` and `CSD_INTR` values follow the stock
//!   `tp4` scan routines (`0x18f0`, `0x259c`, `0x2640`); see the constants below.
//! - `PERI` clock dividers are configured in `main.rs` `init_ports_and_clocks`,
//!   before `CsdScanner::init`. Per-electrode IDAC tuning is not implemented.

use crate::pads::ElectrodePin;
use crate::regs::{csd, gpio, hsiom, read_vol, write_vol};

// Values read from the stock `tp4` image; none has run on hardware in this firmware
// (VERIFY-HW). Stock ORs a RAM word (`0x2000_0114`, sense-clock options in bits 7:6)
// into `CONFIG`; it is taken as 0 here.

/// `CSD_CONFIG` with the block enabled and the sense clock off: bits 31, 24, 23..21,
/// 19, 11 and 5 (stock `0x25d8`, `0x26b8`).
const CONFIG_IDLE: u32 = 0x81E8_0820;
/// `CSD_CONFIG` bit 12: sense clock on. Stock sets it only for the conversion
/// (`0x81E8_1820` at `0x26d8`).
const CONFIG_SENSE_EN: u32 = 1 << 12;

/// `CSD_IDAC` base: IDAC1 mode `0b10` (bits 9:8), IDAC2 mode `0b01` (bits 25:24), both
/// values 0 (stock `0x25c8`). IDAC1 value is bits 7:0, IDAC2 value bits 22:16 (`0x25fc`).
const IDAC_BASE: u32 = 0x0100_0200;
/// `CSD_IDAC` during the `Cmod` precharge: stock keeps the bits in the first mask and
/// ORs the second value in (`0x26d0`, `0x26d4`).
const IDAC_PRECHARGE_KEEP: u32 = 0xFFFF_E800;
const IDAC_PRECHARGE: u32 = 0x4000_06F0;
/// Precharge wait bound in loop passes, as stock (`0x4B << 7` at `0x267e`).
const PRECHARGE_SPINS: u32 = 0x2580;

/// `CSD_STATUS` bit 3: the sampling comparator. Stock waits for it during the `Cmod`
/// precharge (`0x2686`); it does not mean a conversion has ended.
const STATUS_SAMPLE: u32 = 1 << 3;

/// `CSD_INTR` bit 0: conversion done. Stock clears it by writing 1 (`0x190c`).
const INTR_CSD: u32 = 1 << 0;

pub struct CsdScanner {
    resolution_bits: u8,
    idac_mod: u8,
}

impl CsdScanner {
    pub const fn new() -> Self {
        Self {
            resolution_bits: 12,
            idac_mod: 32,
        }
    }

    /// Initialize the `CSD` block and `Cmod` (`P0.4`) AMUXBUS-A connection.
    ///
    /// # Safety
    /// Writes directly to `CSD`, `HSIOM`, and `GPIO` MMIO registers.
    pub unsafe fn init(&mut self, resolution_bits: u8) {
        self.resolution_bits = resolution_bits.clamp(8, 12);

        // Connect Cmod (P0.4) to AMUXBUS-A in analog Hi-Z mode.
        set_pin_drive_mode(0, 4, gpio::DM_ANALOG_HIZ);
        set_pin_hsiom(0, 4, hsiom::SEL_AMUXA);

        // PERI 16-bit dividers for CSD sense & sample clocks are configured in
        // main.rs `init_ports_and_clocks`, before this call.
        // Enable CSD block and modulation IDAC.
        // The conversion-done flag is polled; the CSD interrupt (IRQ 7) stays masked.
        write_vol(csd::INTR_MASK, 0);
        write_vol(csd::INTR, 0xFFFF_FFFF);

        write_vol(csd::IDAC, IDAC_BASE | (self.idac_mod as u32));
        write_vol(csd::CONFIG, CONFIG_IDLE);
    }

    pub fn set_resolution_bits(&mut self, bits: u8) {
        self.resolution_bits = bits.clamp(8, 12);
    }

    /// Scan a single electrode pin and return its raw sigma-delta count.
    ///
    /// # Safety
    /// Modifies `HSIOM`, `GPIO`, and `CSD` registers.
    pub unsafe fn scan_electrode(&self, pin: ElectrodePin) -> u16 {
        // Connect the electrode as a CSD sensor, as stock does (`0x1878`): drive mode
        // analog, pin mux 4. A static AMUXBUS-A connection (6) is for `Cmod` only.
        set_pin_drive_mode(pin.port, pin.pin, gpio::DM_ANALOG_HIZ);
        set_pin_hsiom(pin.port, pin.pin, hsiom::SEL_CSD_SENSE);

        // Program conversion window (2^resolution_bits - 1) in upper 16 bits of CSD_COUNTER.
        // VERIFY-HW: PSoC 4000 CSD_COUNTER PERIOD[31:16] / COUNTER[15:0] trigger semantics.
        let period = ((1u32 << self.resolution_bits) - 1) & 0xFFFF;

        // Precharge `Cmod` as stock does (`0x2640`): sense clock off, a strong IDAC
        // setting until the comparator trips, then the scan setting back.
        write_vol(csd::CONFIG, CONFIG_IDLE);
        let idac = read_vol(csd::IDAC);
        write_vol(csd::IDAC, (idac & IDAC_PRECHARGE_KEEP) | IDAC_PRECHARGE);
        let mut guard = PRECHARGE_SPINS;
        while (read_vol(csd::STATUS) & STATUS_SAMPLE) == 0 && guard > 0 {
            guard -= 1;
        }
        write_vol(csd::IDAC, idac);

        // Convert: sense clock on, then the counter preset starts the window. Stock
        // restarts the sense-clock divider before this (`PERI_DIV_CMD` at `0x265c`);
        // that step is not reproduced.
        write_vol(csd::INTR, INTR_CSD);
        write_vol(csd::CONFIG, CONFIG_IDLE | CONFIG_SENSE_EN);
        write_vol(csd::COUNTER, period << 16);

        // Poll for the done flag, bounded so an unclocked block cannot hang the loop.
        let mut guard = 200_000u32;
        while (read_vol(csd::INTR) & INTR_CSD) == 0 && guard > 0 {
            guard -= 1;
        }
        let raw = (read_vol(csd::COUNTER) & 0xFFFF) as u16;
        write_vol(csd::INTR, INTR_CSD);
        write_vol(csd::CONFIG, CONFIG_IDLE);

        // Disconnect electrode back to GPIO ground (reduces parasitic coupling to neighbors)
        set_pin_hsiom(pin.port, pin.pin, hsiom::SEL_GPIO);
        set_pin_drive_mode(pin.port, pin.pin, gpio::DM_STRONG);
        let dr = read_vol(gpio::prt_dr(pin.port));
        write_vol(gpio::prt_dr(pin.port), dr & !(1u32 << pin.pin));

        raw
    }

    /// Scan all electrodes in `pins` into `out`.
    ///
    /// # Safety
    /// Modifies `HSIOM`, `GPIO`, and `CSD` registers.
    pub unsafe fn scan_all(&self, pins: &[ElectrodePin], out: &mut [u16]) {
        let n = pins.len().min(out.len());
        for i in 0..n {
            out[i] = self.scan_electrode(pins[i]);
        }
    }
}

#[inline(always)]
unsafe fn set_pin_hsiom(port: u8, pin: u8, sel: u32) {
    let reg = hsiom::port_sel(port);
    let shift = (pin as u32) * 4;
    let cur = read_vol(reg) & !(0xFu32 << shift);
    write_vol(reg, cur | ((sel & 0xF) << shift));
}

#[inline(always)]
unsafe fn set_pin_drive_mode(port: u8, pin: u8, dm: u32) {
    let reg = gpio::prt_pc(port);
    let shift = (pin as u32) * 3;
    let cur = read_vol(reg) & !(0x7u32 << shift);
    write_vol(reg, cur | ((dm & 0x7) << shift));
}
