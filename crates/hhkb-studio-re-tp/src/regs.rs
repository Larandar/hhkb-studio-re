//! PSoC 4000 (`CY8C4014LQI-422`) MMIO register map & bootloader contract addresses.
//!
//! All peripheral base addresses below were verified directly against the literal pools
//! of stock `out/tp4.cyacd` (PSoC 4000 bases differ from PSoC 4100/4200!).

/// Factory-programmed 7-bit I2C slave address stored in the last byte of bootloader flash.
pub const FACTORY_I2C_ADDR_PTR: *const u8 = 0x0000_127F as *const u8;

/// Row 255 metadata fields read at startup to mirror stock registers `0x0A..0x0B`, `0x05` and `0x06`.
/// Bootloader application version (metadata `0x12..0x13`), mirrored to regs `0x0A..0x0B`.
pub const META_BL_VER_PTR: *const u16 = 0x0000_3FD2 as *const u16;
/// Bootloadable app minor version (metadata `0x16`), mirrored to reg `0x05`.
pub const META_APP_MINOR_PTR: *const u8 = 0x0000_3FD6 as *const u8;
pub const META_PAD_ID_PTR: *const u8 = 0x0000_3FD7 as *const u8;

/// Stock PSoC 4 `CY_BOOTLOADABLE_APP_RUN_TYPE` SRAM location (`.noinit`).
/// Writing `0x40` (`CY_BOOTLOADABLE_START_BTLDR`) + `SYSRESETREQ` enters the stock bootloader.
/// A 32-bit word: stock stores it with `str` (`tp2` `0x1786`), and the upper bytes
/// must be zero for the bootloader to see `0x40`.
pub const CY_BOOTLOADABLE_APP_RUN_TYPE_PTR: *mut u32 = 0x2000_0064 as *mut u32;
pub const CY_BOOTLOADABLE_START_BTLDR: u32 = 0x40;

/// Cortex-M0 System Control Block & NVIC (`0xE000_E000`).
pub mod cm0 {
    pub const NVIC_ISER: *mut u32 = 0xE000_E100 as *mut u32;
    pub const NVIC_ICER: *mut u32 = 0xE000_E180 as *mut u32;
    pub const NVIC_ICPR: *mut u32 = 0xE000_E280 as *mut u32;
    pub const SCB_AIRCR: *mut u32 = 0xE000_ED0C as *mut u32;
    pub const SCB_SCR: *mut u32 = 0xE000_ED10 as *mut u32;

    pub const AIRCR_VECTKEY_SYSRESETREQ: u32 = 0x05FA_0004;
    pub const SCR_SLEEPDEEP: u32 = 1 << 2;

    pub const IRQ_WDT: u32 = 4;
    pub const IRQ_SCB0: u32 = 5;
    pub const IRQ_CSD: u32 = 7;
    pub const IRQ_TCPWM0: u32 = 8;
}

/// CPUSS (`0x4010_0000`).
pub mod cpuss {
    pub const BASE: usize = 0x4010_0000;
    pub const CONFIG: *mut u32 = (BASE + 0x00) as *mut u32;
    /// Bit 0: `VECT_IN_RAM`, remaps Cortex-M0 vector table to SRAM `0x2000_0000`.
    pub const VECT_IN_RAM: u32 = 1 << 0;
    pub const FLASH_CTL: *mut u32 = (BASE + 0x30) as *mut u32;
}

/// PERI clock divider subsystem (`0x4001_0000`).
pub mod peri {
    pub const BASE: usize = 0x4001_0000;
    pub const DIV_CMD: *mut u32 = BASE as *mut u32;
    pub const PCLK_CTL_BASE: usize = BASE + 0x100;
    pub const DIV_16_CTL_BASE: usize = BASE + 0x300;

    /// `PERI_PCLK_CTL[n]` at `0x4001_0100 + 4n`.
    #[inline(always)]
    pub const fn pclk_ctl(n: usize) -> *mut u32 {
        (PCLK_CTL_BASE + 4 * n) as *mut u32
    }

    /// `PERI_DIV_16_CTL[n]` at `0x4001_0300 + 4n`.
    #[inline(always)]
    pub const fn div_16_ctl(n: usize) -> *mut u32 {
        (DIV_16_CTL_BASE + 4 * n) as *mut u32
    }
}

/// High-Speed I/O Matrix (`0x4002_0000`).
pub mod hsiom {
    pub const BASE: usize = 0x4002_0000;
    pub const PORT_STRIDE: usize = 0x100;
    /// HSIOM pump control register (`0x4002_2000`).
    pub const PUMP: *mut u32 = (BASE + 0x2000) as *mut u32;

    pub const SEL_GPIO: u32 = 0x0;
    /// CapSense sensor connection, switched by the sense clock. Stock connects
    /// every electrode with this value (`tp4` `0x1890`).
    pub const SEL_CSD_SENSE: u32 = 0x4;
    /// Static AMUXBUS-A connection (PSoC 4000 TRM). Stock uses it for `Cmod`
    /// on `P0.4` only (`tp4` `0x25a8`).
    pub const SEL_AMUXA: u32 = 0x6;
    /// CapSense AMUXBUS-B connection (PSoC 4000 TRM).
    pub const SEL_AMUXB: u32 = 0x7;
    /// DeepSleep I2C (SCB0) mux value.
    pub const SEL_DS_I2C: u32 = 0xE;

    /// `HSIOM_PORT_SEL[port]` at `0x4002_0000 + 0x100 * port` (port 3 = `0x4002_0300`).
    #[inline(always)]
    pub const fn port_sel(port: u8) -> *mut u32 {
        (BASE + (port as usize) * PORT_STRIDE) as *mut u32
    }
}

/// SRSSLT: System Resources Lite (`0x4003_0000`).
pub mod srsslt {
    pub const BASE: usize = 0x4003_0000;
    pub const PWR_CONTROL: *mut u32 = BASE as *mut u32;
    pub const CLK_SELECT: *mut u32 = (BASE + 0x28) as *mut u32;
    pub const CLK_ILO_CONFIG: *mut u32 = (BASE + 0x2C) as *mut u32;
    pub const CLK_IMO_CONFIG: *mut u32 = (BASE + 0x30) as *mut u32;
    pub const CLK_DFT_SELECT: *mut u32 = (BASE + 0x34) as *mut u32;
    pub const WDT_DISABLE_KEY: *mut u32 = (BASE + 0x38) as *mut u32;
    pub const WDT_COUNTER: *mut u32 = (BASE + 0x3C) as *mut u32;
    pub const WDT_MATCH: *mut u32 = (BASE + 0x40) as *mut u32;
    pub const SRSS_INTR: *mut u32 = (BASE + 0x44) as *mut u32;
    pub const SRSS_INTR_SET: *mut u32 = (BASE + 0x48) as *mut u32;
    pub const SRSS_INTR_MASK: *mut u32 = (BASE + 0x4C) as *mut u32;
    pub const RES_CAUSE: *mut u32 = (BASE + 0x54) as *mut u32;
    /// IMO trim registers at raw offsets `0x0F08`, `0x0F0C`, `0x0F10`, `0x0F18`
    /// (read from stock; not in the fetched register list).
    pub const CLK_IMO_TRIM1: *mut u32 = (BASE + 0x0F08) as *mut u32;
    pub const CLK_IMO_TRIM2: *mut u32 = (BASE + 0x0F0C) as *mut u32;
    pub const CLK_IMO_TRIM3: *mut u32 = (BASE + 0x0F10) as *mut u32;
    pub const CLK_IMO_TRIM4: *mut u32 = (BASE + 0x0F18) as *mut u32;

    /// Magic key that disables WDT reset on PSoC 4000 SRSSLT (`0xACED8865`).
    pub const WDT_KEY_DISABLE: u32 = 0xACED_8865;
    pub const INTR_WDT_MATCH: u32 = 1 << 0;
}

/// GPIO (`0x4004_0000`, stride `0x100` per port `0..3`).
pub mod gpio {
    pub const BASE: usize = 0x4004_0000;
    pub const PORT_STRIDE: usize = 0x100;

    /// Drive modes (3 bits per pin in `PRT_PC`).
    pub const DM_ANALOG_HIZ: u32 = 0;
    pub const DM_DIG_HIZ: u32 = 1;
    pub const DM_RES_UP: u32 = 2;
    pub const DM_OD_LO: u32 = 4;
    pub const DM_STRONG: u32 = 6;

    #[inline(always)]
    pub const fn prt_dr(port: u8) -> *mut u32 {
        (BASE + (port as usize) * PORT_STRIDE) as *mut u32
    }

    #[inline(always)]
    pub const fn prt_ps(port: u8) -> *const u32 {
        (BASE + (port as usize) * PORT_STRIDE + 0x04) as *const u32
    }

    #[inline(always)]
    pub const fn prt_pc(port: u8) -> *mut u32 {
        (BASE + (port as usize) * PORT_STRIDE + 0x08) as *mut u32
    }

    #[inline(always)]
    pub const fn prt_pc2(port: u8) -> *mut u32 {
        (BASE + (port as usize) * PORT_STRIDE + 0x18) as *mut u32
    }
}

/// SCB0: Serial Communication Block 0 (`0x4006_0000`).
pub mod scb0 {
    pub const BASE: usize = 0x4006_0000;
    pub const CTRL: *mut u32 = BASE as *mut u32;
    pub const STATUS: *const u32 = (BASE + 0x004) as *const u32;
    pub const TX_CTRL: *mut u32 = (BASE + 0x200) as *mut u32;
    pub const TX_FIFO_CTRL: *mut u32 = (BASE + 0x204) as *mut u32;
    pub const TX_FIFO_STATUS: *const u32 = (BASE + 0x208) as *const u32;
    pub const TX_FIFO_WR: *mut u32 = (BASE + 0x240) as *mut u32;
    pub const RX_CTRL: *mut u32 = (BASE + 0x300) as *mut u32;
    pub const RX_FIFO_CTRL: *mut u32 = (BASE + 0x304) as *mut u32;
    pub const RX_FIFO_STATUS: *const u32 = (BASE + 0x308) as *const u32;
    pub const RX_FIFO_RD: *const u32 = (BASE + 0x340) as *const u32;
    pub const I2C_CTRL: *mut u32 = (BASE + 0x060) as *mut u32;
    pub const I2C_STATUS: *const u32 = (BASE + 0x064) as *const u32;
    pub const I2C_M_CMD: *mut u32 = (BASE + 0x068) as *mut u32;
    pub const I2C_S_CMD: *mut u32 = (BASE + 0x06C) as *mut u32;
    pub const I2C_CFG: *mut u32 = (BASE + 0x070) as *mut u32;
    pub const RX_MATCH: *mut u32 = (BASE + 0x310) as *mut u32;
    pub const INTR_CAUSE: *const u32 = (BASE + 0xE00) as *const u32;
    pub const INTR_I2C_EC: *mut u32 = (BASE + 0xE80) as *mut u32;
    pub const INTR_I2C_EC_MASK: *mut u32 = (BASE + 0xE88) as *mut u32;
    pub const INTR_M: *mut u32 = (BASE + 0xF00) as *mut u32;
    pub const INTR_M_MASK: *mut u32 = (BASE + 0xF08) as *mut u32;
    pub const INTR_S: *mut u32 = (BASE + 0xF40) as *mut u32;
    pub const INTR_S_MASK: *mut u32 = (BASE + 0xF48) as *mut u32;
    pub const INTR_TX: *mut u32 = (BASE + 0xF80) as *mut u32;
    pub const INTR_TX_MASK: *mut u32 = (BASE + 0xF88) as *mut u32;
    pub const INTR_RX: *mut u32 = (BASE + 0xFC0) as *mut u32;
    pub const INTR_RX_MASK: *mut u32 = (BASE + 0xFC8) as *mut u32;

    /// `INTR_TX` bit 4: TX FIFO empty/refill request.
    pub const INTR_TX_EMPTY: u32 = 1 << 4;
    /// `TX_FIFO_CTRL` bit 16: clear the TX FIFO (pulse, then write 0).
    pub const TX_FIFO_CLEAR: u32 = 1 << 16;
    /// `INTR_CAUSE` bit 2: SCB0 TX interrupt pending.
    pub const INTR_CAUSE_TX: u32 = 1 << 2;
}

/// CSD: CapSense Sigma-Delta block (`0x4008_0000`).
pub mod csd {
    pub const BASE: usize = 0x4008_0000;
    pub const ID: *const u32 = BASE as *const u32;
    pub const CONFIG: *mut u32 = (BASE + 0x04) as *mut u32;
    pub const IDAC: *mut u32 = (BASE + 0x08) as *mut u32;
    pub const COUNTER: *mut u32 = (BASE + 0x0C) as *mut u32;
    pub const STATUS: *const u32 = (BASE + 0x10) as *const u32;
    pub const INTR: *mut u32 = (BASE + 0x14) as *mut u32;
    pub const INTR_MASK: *mut u32 = (BASE + 0x1C) as *mut u32;
}

#[inline(always)]
pub unsafe fn read_vol(ptr: *const u32) -> u32 {
    core::ptr::read_volatile(ptr)
}

#[inline(always)]
pub unsafe fn write_vol(ptr: *mut u32, val: u32) {
    core::ptr::write_volatile(ptr, val);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regs_offsets_match_docs() {
        assert_eq!(srsslt::CLK_SELECT as usize, 0x4003_0028);
        assert_eq!(srsslt::CLK_ILO_CONFIG as usize, 0x4003_002C);
        assert_eq!(srsslt::CLK_IMO_CONFIG as usize, 0x4003_0030);
        assert_eq!(srsslt::CLK_DFT_SELECT as usize, 0x4003_0034);
        assert_eq!(srsslt::WDT_DISABLE_KEY as usize, 0x4003_0038);
        assert_eq!(srsslt::WDT_COUNTER as usize, 0x4003_003C);
        assert_eq!(srsslt::WDT_MATCH as usize, 0x4003_0040);
        assert_eq!(srsslt::SRSS_INTR as usize, 0x4003_0044);
        assert_eq!(srsslt::SRSS_INTR_SET as usize, 0x4003_0048);
        assert_eq!(srsslt::SRSS_INTR_MASK as usize, 0x4003_004C);
        assert_eq!(srsslt::RES_CAUSE as usize, 0x4003_0054);
        assert_eq!(hsiom::PUMP as usize, 0x4002_2000);
        assert_eq!(scb0::I2C_STATUS as usize, 0x4006_0064);
        assert_eq!(scb0::I2C_M_CMD as usize, 0x4006_0068);
        assert_eq!(scb0::I2C_CFG as usize, 0x4006_0070);
        assert_eq!(scb0::INTR_M as usize, 0x4006_0F00);
        assert_eq!(scb0::INTR_M_MASK as usize, 0x4006_0F08);
        assert_eq!(cpuss::CONFIG as usize, 0x4010_0000);
        assert_eq!(cpuss::FLASH_CTL as usize, 0x4010_0030);
        assert_eq!(META_BL_VER_PTR as usize, 0x3FD2);
        assert_eq!(META_APP_MINOR_PTR as usize, 0x3FD6);
        assert_eq!(META_PAD_ID_PTR as usize, 0x3FD7);
    }
}
