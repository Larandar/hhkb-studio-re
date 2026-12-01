//! What the stock firmware says about pins and matrix positions, so prober
//! output can be read against it.

use hhkb_studio_re_board::gpio::Pin;
use hhkb_studio_re_board::matrix::{COL_PINS, COLS, ROW_PINS, ROWS};

/// Default layer of the stock keymap (image offset 0x15770, 16-bit QMK
/// keycodes, 8 rows of 15). `.` is an unused position; `(pad)` positions are
/// virtual keys the stock firmware presses for gesture pad actions.
#[rustfmt::skip]
pub const STOCK_LAYER0: [[&str; COLS]; ROWS] = [
    ["Esc", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "\\", "`"],
    ["Tab", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]", "Del", "Bspc"],
    ["LCtrl", "A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'", ".", ".", "Enter"],
    ["LShift", "Z", "X", "C", "V", "B", "N", "M", ",", ".", "/", ".", ".", "RShift", "Fn"],
    [".", ".", "LAlt", "LGui", ".", "Space", ".", ".", "RGui", "RAlt", ".", ".", ".", ".", "."],
    [".", ".", ".", ".", "MouseL(0xF4)", "MouseMid(MO2)", "MouseR(0xF6)", ".", ".", ".", ".", "(pad)", "(pad)", ".", "."],
    [".", ".", ".", ".", ".", ".", ".", ".", ".", ".", ".", "(pad)", "(pad)", ".", "."],
];

/// Atomic role code for a pin, for the survey `role=` field. No spaces, so it
/// parses as one token; the stock addresses it hints at are in the comments.
pub fn pin_role_code(p: Pin) -> &'static str {
    if ROW_PINS.contains(&p) {
        return "matrix-row";
    }
    if COL_PINS.contains(&p) {
        return "matrix-col";
    }
    match (p.port, p.pin) {
        (0, 4..=7) => "stock-0x801e278", // role unknown
        (1, 0..=3) => "pad?",            // stock pin table at 0x0801e0a8, one per pad?
        _ => "-",
    }
}
