//! Keymap, transcribed from the stock firmware's default and Fn layers
//! (16-bit QMK keycodes at image offset 0x15770, 8 rows of 15 per layer).
//!
//! Positions are (matrix row, matrix column) exactly as stock numbers them,
//! so this should type correctly without any measuring. `hhkb-studio-re-prober`'s
//! `matrix` command prints the same positions with the stock legend, to
//! confirm on the real board.
//!
//! Left out for now: stock layers 2 and 3 (PFU's Bluetooth/profile keycodes),
//! the virtual keys the gesture pads press (rows 5 to 7, columns 11 and 12 and
//! (7,3), (7,4)), and the DIP switch remaps.

use rmk::types::action::KeyAction;
use rmk::{a, k, mo};

pub const ROW: usize = hhkb_studio_re_board::matrix::ROWS;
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
        ],
    ]
}
