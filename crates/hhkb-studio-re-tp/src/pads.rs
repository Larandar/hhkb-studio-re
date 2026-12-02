//! Compile-time per-pad electrode pin tables (`CapSense_FLASH_IO_STRUCT`).
//!
//! Select exactly one pad feature: `s-l`, `f-l` (default), `f-r`, or `s-r`.
//! Pin orders are verified against stock `tp1..4.cyacd` (`docs/touchpad-protocol.md`).

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ElectrodePin {
    pub port: u8,
    pub pin: u8,
}

impl ElectrodePin {
    pub const fn new(port: u8, pin: u8) -> Self {
        Self { port, pin }
    }
}

pub const MAX_ELECTRODES: usize = 13;

#[cfg(any(
    all(feature = "s-l", feature = "f-l"),
    all(feature = "s-l", feature = "f-r"),
    all(feature = "s-l", feature = "s-r"),
    all(feature = "f-l", feature = "f-r"),
    all(feature = "f-l", feature = "s-r"),
    all(feature = "f-r", feature = "s-r"),
))]
compile_error!("Enable exactly one pad feature: `s-l`, `f-l`, `f-r`, or `s-r` (use --no-default-features --features <pad>)");

#[cfg(not(any(feature = "s-l", feature = "f-l", feature = "f-r", feature = "s-r")))]
compile_error!("Enable one pad feature: `s-l`, `f-l`, `f-r`, or `s-r`");

/// Side Left (`tp1.cyacd`, I2C 0x08, Pad ID 0x12, 12 electrodes).
pub const PINS_SL: [ElectrodePin; 12] = [
    ElectrodePin::new(1, 0),
    ElectrodePin::new(0, 7),
    ElectrodePin::new(0, 6),
    ElectrodePin::new(0, 5),
    ElectrodePin::new(0, 3),
    ElectrodePin::new(1, 3),
    ElectrodePin::new(1, 4),
    ElectrodePin::new(2, 0),
    ElectrodePin::new(1, 7),
    ElectrodePin::new(1, 6),
    ElectrodePin::new(1, 5),
    ElectrodePin::new(0, 1),
];

/// Front Left (`tp2.cyacd`, I2C 0x09, Pad ID 0x22, 10 electrodes).
pub const PINS_FL: [ElectrodePin; 10] = [
    ElectrodePin::new(0, 6),
    ElectrodePin::new(0, 5),
    ElectrodePin::new(0, 3),
    ElectrodePin::new(1, 3),
    ElectrodePin::new(1, 4),
    ElectrodePin::new(1, 5),
    ElectrodePin::new(1, 6),
    ElectrodePin::new(1, 7),
    ElectrodePin::new(2, 0),
    ElectrodePin::new(0, 0),
];

/// Front Right (`tp3.cyacd`, I2C 0x0A, Pad ID 0x32, 13 electrodes).
pub const PINS_FR: [ElectrodePin; 13] = [
    ElectrodePin::new(0, 1),
    ElectrodePin::new(0, 0),
    ElectrodePin::new(1, 7),
    ElectrodePin::new(2, 0),
    ElectrodePin::new(1, 6),
    ElectrodePin::new(1, 5),
    ElectrodePin::new(1, 4),
    ElectrodePin::new(1, 3),
    ElectrodePin::new(0, 3),
    ElectrodePin::new(0, 5),
    ElectrodePin::new(0, 6),
    ElectrodePin::new(0, 7),
    ElectrodePin::new(1, 0),
];

/// Side Right (`tp4.cyacd`, I2C 0x0B, Pad ID 0x42, 12 electrodes).
pub const PINS_SR: [ElectrodePin; 12] = [
    ElectrodePin::new(1, 0),
    ElectrodePin::new(0, 7),
    ElectrodePin::new(0, 6),
    ElectrodePin::new(0, 5),
    ElectrodePin::new(0, 3),
    ElectrodePin::new(1, 3),
    ElectrodePin::new(2, 0),
    ElectrodePin::new(1, 4),
    ElectrodePin::new(1, 5),
    ElectrodePin::new(1, 6),
    ElectrodePin::new(1, 7),
    ElectrodePin::new(0, 0),
];

#[cfg(feature = "s-l")]
pub const ACTIVE_PINS: &[ElectrodePin] = &PINS_SL;
#[cfg(feature = "s-l")]
pub const DEFAULT_PAD_ID: u8 = 0x12;
/// This pad's 7-bit I2C address, used if the factory byte at `0x127F` is unusable.
#[cfg(feature = "s-l")]
pub const DEFAULT_I2C_ADDR: u8 = 0x08;
#[cfg(feature = "s-l")]
pub const DEFAULT_SENSITIVITY: u8 = 0x18;

#[cfg(feature = "f-l")]
pub const ACTIVE_PINS: &[ElectrodePin] = &PINS_FL;
#[cfg(feature = "f-l")]
pub const DEFAULT_PAD_ID: u8 = 0x22;
/// This pad's 7-bit I2C address, used if the factory byte at `0x127F` is unusable.
#[cfg(feature = "f-l")]
pub const DEFAULT_I2C_ADDR: u8 = 0x09;
#[cfg(feature = "f-l")]
pub const DEFAULT_SENSITIVITY: u8 = 0x23;

#[cfg(feature = "f-r")]
pub const ACTIVE_PINS: &[ElectrodePin] = &PINS_FR;
#[cfg(feature = "f-r")]
pub const DEFAULT_PAD_ID: u8 = 0x32;
/// This pad's 7-bit I2C address, used if the factory byte at `0x127F` is unusable.
#[cfg(feature = "f-r")]
pub const DEFAULT_I2C_ADDR: u8 = 0x0A;
#[cfg(feature = "f-r")]
pub const DEFAULT_SENSITIVITY: u8 = 0x23;

#[cfg(feature = "s-r")]
pub const ACTIVE_PINS: &[ElectrodePin] = &PINS_SR;
#[cfg(feature = "s-r")]
pub const DEFAULT_PAD_ID: u8 = 0x42;
/// This pad's 7-bit I2C address, used if the factory byte at `0x127F` is unusable.
#[cfg(feature = "s-r")]
pub const DEFAULT_I2C_ADDR: u8 = 0x0B;
#[cfg(feature = "s-r")]
pub const DEFAULT_SENSITIVITY: u8 = 0x18;
