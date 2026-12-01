//! HHKB Studio firmup toolkit.
//!
//! Protocol reversed from the HHKB Studio Keymap Tool v1.1.2 (the Studio
//! `F7.../F6...` firmup dialect, distinct from l3tnun's Hybrid `AA AA/E0` one).
//! See `../../docs/firmup-protocol.md` and `../../docs/flash-path.md`.
//!
//! - [`protocol`]: frame builders, checksums, and the MCU reflash plan (pure).
//! - [`container`]: PFU firmware container parsing (pure).
//! - [`hid`]: Linux hidraw enumerate, send, and timed receive.
//! - [`flash`]: staged reflash orchestration against the device.

pub mod container;
pub mod flash;
pub mod hid;
pub mod protocol;
