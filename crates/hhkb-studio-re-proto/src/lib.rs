//! Pure, hardware-free codecs for the host links of the HHKB Studio: hex
//! argument parsing, the STM32 <-> nRF52 Bluetooth frame format, and the
//! gesture-pad live frame with its wake-then-poll state machine.
#![cfg_attr(not(test), no_std)]

pub mod hex;
pub mod bt;
pub mod padboot;
pub mod touchpad;
pub mod zones;
