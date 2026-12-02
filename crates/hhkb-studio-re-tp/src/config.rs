//! Stock-compatible EZI2C register buffer (`0x00..0x1F`) + runtime pipeline
//! configuration (`0x20..0x2F`) + extended output payload (`0x30..0x3F`).

pub const EZI2C_BUF_LEN: usize = 64;

/// Stock bootloader trigger register and magic value.
pub const REG_BOOTLOADER_CMD: usize = 0x04;
pub const BOOTLOADER_MAGIC: u8 = 0xAA;

/// Custom firmware identification magic at `0x0C..0x0D` ("CY").
pub const CUSTOM_MAGIC: [u8; 2] = [b'C', b'Y'];

/// Runtime config protocol version (`0x20`).
pub const CONFIG_VER: u8 = 0x01;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum FilterMode {
    RawBypass = 0,
    Iir = 1,
    Median3Iir = 2,
}

impl FilterMode {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::RawBypass,
            2 => Self::Median3Iir,
            _ => Self::Iir,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum OutputMode {
    Gesture = 0,
    MidiCc = 1,
    MidiPitchBend = 2,
    MidiZones = 3,
    RawDiffs = 4,
}

impl OutputMode {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::MidiCc,
            2 => Self::MidiPitchBend,
            3 => Self::MidiZones,
            4 => Self::RawDiffs,
            _ => Self::Gesture,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum IntPolicy {
    OnChange = 0,
    EveryFrame = 1,
    Suppress = 2,
}

impl IntPolicy {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::EveryFrame,
            2 => Self::Suppress,
            _ => Self::OnChange,
        }
    }
}

/// Decoded 16-byte runtime configuration block (`0x20..0x2F`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct RuntimeConfig {
    pub csd_bits: u8,
    pub active_hz: u8,
    pub sleep_hz: u8,
    pub idle_timeout_ds: u8,
    pub filter_mode: FilterMode,
    pub iir_alpha: u8,
    pub deadzone: u8,
    pub output_mode: OutputMode,
    pub zone_count: u8,
    pub touch_thresh: u8,
    pub noise_thresh: u8,
    pub int_policy: IntPolicy,
    pub raw_page: u8,
    pub flags: u8,
    pub commit_seq: u8,
}

/// Slowest sleep scan rate accepted from the host (see `from_wire`).
pub const MIN_SLEEP_HZ: u8 = 4;

impl RuntimeConfig {
    pub const FLAG_INVERT_AXIS: u8 = 1 << 0;
    pub const FLAG_RELATIVE_DELTA: u8 = 1 << 1;
    pub const FLAG_FORCE_RECAL: u8 = 1 << 2;

    pub const fn default_stock_compat() -> Self {
        Self {
            csd_bits: 12,
            active_hz: 35,
            sleep_hz: 6,
            idle_timeout_ds: 10,
            filter_mode: FilterMode::Iir,
            iir_alpha: 128,
            deadzone: 1,
            output_mode: OutputMode::Gesture,
            zone_count: 4,
            touch_thresh: 24,
            noise_thresh: 10,
            int_policy: IntPolicy::OnChange,
            raw_page: 0,
            flags: 0,
            commit_seq: 0,
        }
    }

    pub fn from_wire(bytes: &[u8; 16]) -> Self {
        Self {
            csd_bits: bytes[1].clamp(8, 12),
            active_hz: bytes[2].clamp(10, 250),
            // As stock, an address match does not wake a sleeping pad: it holds
            // `SCL` until the next scan tick. Hosts give up after 650 ms (RMK)
            // or 1 s (console), and the ILO may run at half its nominal rate,
            // so the slowest sleep rate is 4 Hz (500 ms at worst). 0 = no sleep.
            sleep_hz: match bytes[3] {
                0 => 0,
                hz => hz.clamp(MIN_SLEEP_HZ, 30),
            },
            idle_timeout_ds: bytes[4],
            filter_mode: FilterMode::from_u8(bytes[5]),
            iir_alpha: bytes[6].max(1),
            deadzone: bytes[7].min(32),
            output_mode: OutputMode::from_u8(bytes[8]),
            zone_count: bytes[9].clamp(2, 8),
            touch_thresh: bytes[10].max(4),
            noise_thresh: bytes[11].max(2),
            int_policy: IntPolicy::from_u8(bytes[12]),
            raw_page: bytes[13] & 0x01,
            flags: bytes[14],
            commit_seq: bytes[15],
        }
    }

    pub fn to_wire(&self) -> [u8; 16] {
        [
            CONFIG_VER,
            self.csd_bits,
            self.active_hz,
            self.sleep_hz,
            self.idle_timeout_ds,
            self.filter_mode as u8,
            self.iir_alpha,
            self.deadzone,
            self.output_mode as u8,
            self.zone_count,
            self.touch_thresh,
            self.noise_thresh,
            self.int_policy as u8,
            self.raw_page,
            self.flags,
            self.commit_seq,
        ]
    }
}

/// 64-byte EZI2C register bank shared between `SCB0` ISR and main loop.
pub struct EzI2cRegs {
    pub buf: [u8; EZI2C_BUF_LEN],
    pub reg_ptr: u8,
    pub pad_id: u8,
    pub app_ver: u16,
    pub bootloader_requested: bool,
    last_commit_seq: u8,
    rd_idx: u8,
}

impl EzI2cRegs {
    pub const fn new(pad_id: u8, app_ver: u16, default_sens: u8) -> Self {
        let mut buf = [0u8; EZI2C_BUF_LEN];
        buf[0x01] = 0x40; // default scale = 64 (0x0040 LE)
        buf[0x02] = 0x00;
        buf[0x03] = 0x02; // direction base
        buf[0x05] = 0x00;
        buf[0x06] = pad_id;
        buf[0x07] = 0x01; // active
        buf[0x08] = default_sens;
        buf[0x09] = 0x3C; // 60 (~1.0s idle timeout)
        buf[0x0A] = (app_ver & 0xFF) as u8;
        buf[0x0B] = (app_ver >> 8) as u8;
        buf[0x0C] = CUSTOM_MAGIC[0];
        buf[0x0D] = CUSTOM_MAGIC[1];

        // Default runtime config at 0x20..0x2F
        buf[0x20] = CONFIG_VER;
        buf[0x21] = 12;
        buf[0x22] = 35;
        buf[0x23] = 6;
        buf[0x24] = 10;
        buf[0x25] = FilterMode::Iir as u8;
        buf[0x26] = 128;
        buf[0x27] = 1;
        buf[0x28] = OutputMode::Gesture as u8;
        buf[0x29] = 4;
        buf[0x2A] = 24;
        buf[0x2B] = 10;
        buf[0x2C] = IntPolicy::OnChange as u8;
        buf[0x2D] = 0;
        buf[0x2E] = 0;
        buf[0x2F] = 0;

        Self {
            buf,
            reg_ptr: 0,
            pad_id,
            app_ver,
            bootloader_requested: false,
            last_commit_seq: 0,
            rd_idx: 0,
        }
    }

    pub fn set_identity(&mut self, pad_id: u8, app_ver: u16, app_minor: u8) {
        self.pad_id = pad_id;
        self.app_ver = app_ver;
        self.buf[0x05] = app_minor;
        self.buf[0x06] = pad_id;
        self.buf[0x0A] = (app_ver & 0xFF) as u8;
        self.buf[0x0B] = (app_ver >> 8) as u8;
    }

    /// Called by `SCB0` ISR on each host-written data byte after register-pointer byte.
    pub fn write_byte(&mut self, val: u8) {
        let idx = self.reg_ptr as usize;
        self.reg_ptr = self.reg_ptr.saturating_add(1);
        // Past the end of the block a write is dropped, as a read returns 0xFF there.
        // Wrapping would let offset 0x44 reach the bootloader request at 0x04.
        if idx >= EZI2C_BUF_LEN {
            return;
        }

        if idx == REG_BOOTLOADER_CMD {
            self.buf[idx] = val;
            if val == BOOTLOADER_MAGIC {
                self.bootloader_requested = true;
            }
            return;
        }

        // Read-only regions: pad ID (0x05..0x06), fw version/magic (0x0A..0x0D),
        // live/event outputs (0x11..0x1F), extended outputs (0x30..0x3F).
        // Reg 0x07: 4 and 6 are ignored (sleep without a wake source); other values are kept.
        let writable = match idx {
            0x07 => !matches!(val, 0x04 | 0x06),
            _ => matches!(idx, 0x00..=0x03 | 0x08..=0x09 | 0x20..=0x2F),
        };
        if writable {
            self.buf[idx] = val;
        }
    }

    /// Called by `SCB0` ISR on each host-read byte.
    pub fn read_byte(&mut self) -> u8 {
        let idx = (self.reg_ptr as usize) & (EZI2C_BUF_LEN - 1);
        self.reg_ptr = self.reg_ptr.wrapping_add(1);
        self.buf[idx]
    }

    /// Start a read transaction: TX bytes are served from the current `reg_ptr`.
    pub fn begin_read(&mut self) {
        self.rd_idx = self.reg_ptr;
    }

    /// Next byte for the TX FIFO. Reads past the end of the 64-byte buffer return `0xFF`
    /// and do not advance the index. `reg_ptr` is not modified.
    pub fn next_tx_byte(&mut self) -> u8 {
        if (self.rd_idx as usize) >= EZI2C_BUF_LEN {
            return 0xFF;
        }
        let b = self.buf[self.rd_idx as usize];
        self.rd_idx += 1;
        b
    }

    /// Check if STM32 committed a new runtime config block (`0x2F` changed).
    pub fn take_committed_config(&mut self) -> Option<RuntimeConfig> {
        let seq = self.buf[0x2F];
        if seq == self.last_commit_seq {
            return None;
        }
        self.last_commit_seq = seq;
        let mut wire = [0u8; 16];
        wire.copy_from_slice(&self.buf[0x20..0x30]);
        // Clear self-clearing force-recalibration bit in wire buffer.
        self.buf[0x2E] &= !RuntimeConfig::FLAG_FORCE_RECAL;
        Some(RuntimeConfig::from_wire(&wire))
    }

    /// Minimal image: fixed identity registers `0x0E..0x0F` (kind, revision).
    pub fn set_minimal_identity(&mut self, kind: u8, rev: u8) {
        self.buf[0x0E] = kind;
        self.buf[0x0F] = rev;
    }

    pub fn scale(&self) -> u16 {
        u16::from_le_bytes([self.buf[0x01], self.buf[0x02]])
    }

    pub fn dir_base(&self) -> u8 {
        self.buf[0x03]
    }

    /// Publish the pad's own power state (reg `0x07`). Host writes of `4` or `6` are
    /// ignored: no state is ever selected without a wake source.
    pub fn set_power_state(&mut self, state: u8) {
        self.buf[0x07] = state;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ezi2c_read_13_from_0x11() {
        let mut regs = EzI2cRegs::new(0, 0, 0);

        // Case 1: 13-byte read starting at 0x11 (within the live/event region).
        for i in 0..13 {
            regs.buf[0x11 + i] = 0xA0 + i as u8;
        }
        regs.reg_ptr = 0x11;
        regs.begin_read();
        let got: [u8; 13] = core::array::from_fn(|_| regs.next_tx_byte());
        let want: [u8; 13] = core::array::from_fn(|i| 0xA0 + i as u8);
        assert_eq!(got, want);
        assert_eq!(regs.reg_ptr, 0x11);

        // Case 2: read crossing the end of the 64-byte buffer (0x3C..0x40, then 0xFF).
        for i in 0..4 {
            regs.buf[0x3C + i] = 0x50 + i as u8;
        }
        regs.reg_ptr = 0x3C;
        regs.begin_read();
        let got: [u8; 8] = core::array::from_fn(|_| regs.next_tx_byte());
        assert_eq!(got, [0x50, 0x51, 0x52, 0x53, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(regs.reg_ptr, 0x3C);
    }

    #[test]
    fn reg7_writes_never_sleep() {
        let mut regs = EzI2cRegs::new(0x22, 0x0100, 0);
        for v in [6u8, 4u8] {
            regs.reg_ptr = 0x07;
            regs.write_byte(v);
            assert_eq!(regs.buf[0x07], 0x01);
        }
        regs.set_power_state(0x03);
        regs.reg_ptr = 0x07;
        regs.write_byte(6);
        assert_eq!(regs.buf[0x07], 0x03);
        assert!(!regs.bootloader_requested);
        assert!(crate::minimal::decide(&regs, false, false) == crate::minimal::Action::Stay);
    }

    fn after_writes(ptr: u8, bytes: &[u8]) -> EzI2cRegs {
        let mut regs = EzI2cRegs::new(0x22, 0x0100, 0);
        regs.reg_ptr = ptr;
        for &b in bytes {
            regs.write_byte(b);
        }
        regs
    }

    #[test]
    fn escape_hatch_two_byte_write() {
        assert!(after_writes(0x04, &[0xAA]).bootloader_requested);
    }

    #[test]
    fn escape_hatch_pfu_six_byte_write() {
        // Wire bytes [00 00 40 00 02 AA]: the first is the register pointer (0), the
        // other five land in regs 0..4, so 0xAA is reg 0x04.
        let regs = after_writes(0x00, &[0x00, 0x40, 0x00, 0x02, 0xAA]);
        assert!(regs.bootloader_requested);
        assert_eq!(&regs.buf[..5], &[0x00, 0x40, 0x00, 0x02, 0xAA]);
    }

    #[test]
    fn no_escape_on_other_values() {
        assert!(!after_writes(0x04, &[0xAB]).bootloader_requested);
        assert!(!after_writes(0x03, &[0xAA]).bootloader_requested);
        assert!(!after_writes(0x05, &[0xAA]).bootloader_requested);
    }
}
