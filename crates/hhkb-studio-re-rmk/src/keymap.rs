//! Keymap, transcribed from the stock firmware's default and Fn layers
//! (16-bit QMK keycodes at image offset 0x15770, 8 rows of 15 per layer).
//!
//! Positions are (matrix row, matrix column) exactly as stock numbers them,
//! so this should type correctly without any measuring. `hhkb-studio-re-prober`'s
//! `matrix` command prints the same positions with the stock legend, to
//! confirm on the real board.
//!
//! Rows 0 to 6 are the scanned matrix. Rows 7 to 10 are virtual and never
//! scanned: one row per touch pad (Side Left, Front Left, Front Right, Side
//! Right), filled by `zonekeys` with zone gestures (columns: see
//! `hhkb_studio_re_proto::zones::position`). Layer 1 is Transparent there, so
//! layer 0 bindings still apply under Fn. The pad bindings are DEMO DEFAULTS.
//!
//! Left out for now: stock layers 2 and 3 (PFU's Bluetooth/profile keycodes),
//! the stock virtual keys the gesture pads press (rows 5 to 7, columns 11 and
//! 12 and (7,3), (7,4)), and the DIP switch remaps.

use rmk::types::action::KeyAction;
use rmk::{a, k, mo};

/// Rows the scanner reads.
pub const SCAN_ROW: usize = hhkb_studio_re_board::matrix::ROWS;
/// Keymap rows: the scanned ones plus the virtual pad rows.
pub const ROW: usize = hhkb_studio_re_proto::zones::KEYMAP_ROWS;
pub const COL: usize = hhkb_studio_re_board::matrix::COLS;
pub const NUM_LAYER: usize = 2;

const XXX: KeyAction = a!(No);
const ___: KeyAction = a!(Transparent);

#[rustfmt::skip]
pub const fn default_keymap() -> [[[KeyAction; COL]; ROW]; NUM_LAYER] {
    [
        // Layer 0. (1,13) and (1,14) are Delete and Backspace in stock; the US
        // board has one key there, so one of the two has no switch.
        // Mouse buttons, row 5: stock has BTN1 (0xF4), MO(2), BTN3 (0xF6).
        [
            [k!(Escape), k!(Kc1), k!(Kc2), k!(Kc3), k!(Kc4), k!(Kc5), k!(Kc6), k!(Kc7), k!(Kc8), k!(Kc9), k!(Kc0), k!(Minus), k!(Equal), k!(Backslash), k!(Grave)],
            [k!(Tab), k!(Q), k!(W), k!(E), k!(R), k!(T), k!(Y), k!(U), k!(I), k!(O), k!(P), k!(LeftBracket), k!(RightBracket), k!(Delete), k!(Backspace)],
            [k!(LCtrl), k!(A), k!(S), k!(D), k!(F), k!(G), k!(H), k!(J), k!(K), k!(L), k!(Semicolon), k!(Quote), XXX, XXX, k!(Enter)],
            [k!(LShift), k!(Z), k!(X), k!(C), k!(V), k!(B), k!(N), k!(M), k!(Comma), k!(Dot), k!(Slash), XXX, XXX, k!(RShift), mo!(1)],
            [XXX, XXX, k!(LAlt), k!(LGui), XXX, k!(Space), XXX, XXX, k!(RGui), k!(RAlt), XXX, XXX, XXX, XXX, XXX],
            [XXX, XXX, XXX, XXX, k!(MouseBtn1), k!(MouseBtn3), k!(MouseBtn2), XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX],
            [XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX],
            // Virtual rows, one per pad: DEMO DEFAULT, edit freely. Columns 0..5
            // taps by zone, 6..11 holds by zone, 12 slide step forward, 13 back.
            // Side Left: slide steps scroll the wheel (flip `reversed` if backwards).
            [XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, k!(MouseWheelDown), k!(MouseWheelUp), XXX],
            // Front Left: unbound.
            [XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX],
            // Front Right: taps play/pause, volume down, volume up; hold on zone 2 mutes.
            [k!(MediaPlayPause), k!(AudioVolDown), k!(AudioVolUp), XXX, XXX, XXX, XXX, XXX, k!(AudioMute), XXX, XXX, XXX, XXX, XXX, XXX],
            // Side Right: as Side Left.
            [XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, k!(MouseWheelDown), k!(MouseWheelUp), XXX],
        ],
        // Layer 1 (Fn), as stock.
        [
            [k!(SystemPower), k!(F1), k!(F2), k!(F3), k!(F4), k!(F5), k!(F6), k!(F7), k!(F8), k!(F9), k!(F10), k!(F11), k!(F12), k!(Insert), k!(Delete)],
            [k!(CapsLock), ___, ___, ___, ___, ___, ___, ___, k!(PrintScreen), k!(ScrollLock), k!(Pause), k!(Up), ___, k!(Backspace), k!(Backspace)],
            [___, k!(AudioVolDown), k!(AudioVolUp), k!(AudioMute), k!(MediaEject), ___, k!(KpAsterisk), k!(KpSlash), k!(Home), k!(PageUp), k!(Left), k!(Right), ___, ___, k!(KpEnter)],
            [___, ___, ___, ___, ___, ___, k!(KpPlus), k!(KpMinus), k!(End), k!(PageDown), k!(Down), ___, ___, ___, ___],
            [___, ___, ___, ___, ___, ___, ___, ___, k!(Stop), ___, ___, ___, ___, ___, ___],
            [XXX, XXX, XXX, XXX, k!(MouseBtn1), k!(MouseBtn3), k!(MouseBtn2), XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX],
            [XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX, XXX],
            // Virtual rows: Transparent, layer 0 applies.
            [___; COL], [___; COL], [___; COL], [___; COL],
        ],
    ]
}
