//! The key matrix, as the stock firmware wires and scans it.
//!
//! Stock keeps two pin tables (rows at 0x0801e078, columns at 0x0801e03c) and
//! scans like any QMK `COL2ROW` board: one row at a time becomes an open-drain
//! output held low, the columns are inputs with pull-ups, and a column that
//! reads low is a pressed key. Current therefore runs column -> diode -> row.
//!
//! Stock declares an eighth row on PE15, a pin this package does not have. It
//! holds virtual keys (gesture pad actions) and is left out here.

use embassy_time::{Duration, Timer, block_for};

use crate::gpio::{Pin, Pull, pa, pb, pc};

pub const ROWS: usize = 7;
pub const COLS: usize = 15;

pub const ROW_PINS: [Pin; ROWS] = [pb(15), pb(14), pb(13), pb(12), pb(11), pb(10), pa(15)];

#[rustfmt::skip]
pub const COL_PINS: [Pin; COLS] = [
    pc(15), pc(14), pc(2), pc(12), pc(11), pc(10), pc(9), pc(8),
    pc(7), pc(6), pc(0), pc(4), pc(3), pc(1), pc(13),
];

/// Puts every matrix pin in the stock idle state: input with pull-up.
pub fn idle() {
    for p in ROW_PINS.iter().chain(COL_PINS.iter()) {
        p.input(Pull::Up);
    }
}

/// Returns every matrix pin to analog, for the HAL to take over.
pub fn release() {
    for p in ROW_PINS.iter().chain(COL_PINS.iter()) {
        p.release();
    }
}

fn read_columns() -> u16 {
    let mut bits = 0;
    for (c, pin) in COL_PINS.iter().enumerate() {
        if !pin.is_high() {
            bits |= 1 << c;
        }
    }
    bits
}

/// Scans one row the stock way. Bit `c` set means the key at (row, c) is down.
/// Call `idle` first.
pub async fn scan_row(row: usize) -> u16 {
    ROW_PINS[row].open_drain_low();
    Timer::after(Duration::from_micros(50)).await;
    let bits = read_columns();
    ROW_PINS[row].input(Pull::Up);
    bits
}

/// Blocking check for "a key is held", for use at boot before the executor
/// has anything else to do. A key counts when it reads down on two scans 20 ms
/// apart. Leaves the pins released.
///
/// Only rows 0 to 5 count. Row 6 (`PA15`) has no physical key in the stock
/// keymap, and on hardware position (6, 4) reads closed with nothing pressed
/// (probably a DIP switch, unconfirmed), which would send every boot to the
/// bootloader.
pub fn any_key_held() -> bool {
    const KEY_ROWS: usize = 6;
    let mut seen = [0u16; ROWS];
    let mut held = false;
    idle();
    block_for(Duration::from_millis(2));
    for pass in 0..2 {
        for (r, pin) in ROW_PINS.iter().enumerate().take(KEY_ROWS) {
            pin.open_drain_low();
            block_for(Duration::from_micros(50));
            let bits = read_columns();
            pin.input(Pull::Up);
            if pass == 0 {
                seen[r] = bits;
            } else if bits & seen[r] != 0 {
                held = true;
            }
        }
        block_for(Duration::from_millis(20));
    }
    release();
    held
}
