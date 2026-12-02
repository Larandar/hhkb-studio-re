# Touchpad zones

Zones turn the four touchpads into ordinary RMK keys. The pure logic lives in `crates/hhkb-studio-re-proto/src/zones.rs`, the key injection in `crates/hhkb-studio-re-rmk/src/zonekeys.rs`, and the bindings in `crates/hhkb-studio-re-rmk/src/keymap.rs`. MIDI output is unchanged and runs alongside. Nothing here writes to any pad register: zones only consume the frames the wake-then-poll driver already reads (see [touchpad-protocol.md](touchpad-protocol.md)). Confidence tags follow [README.md](../README.md#confidence-tags).

## Model

1. A pad frame gives a centroid `0..=64` and a two-finger flag.
2. A per-pad `ZoneRecognizer` splits the strip into 1 to 6 zones and emits gestures.
3. `zonekeys::post` queues each gesture. A separate injector task presses and releases a virtual key position through `rmk::event::publish_event_async`.
4. RMK resolves the position through the keymap, so layers apply. The layer is cached at press and reused for the release.

Gestures:

| Gesture | Emitted | Key edge |
| --- | --- | --- |
| `tap` (zone = landing zone) | On release, if the touch lasted at most `tap_max_ms` | Pulse: press, 20 ms (estimate), release |
| `hold_start` | When the touch reaches `hold_ms` without moving past `slide_threshold` | Press |
| `hold_end` | On release, on a second finger, on slide start, or when the pad is lost | Release |
| `slide_fwd` / `slide_back` (zone = zone entered) | One per zone crossed, with hysteresis | Pulse |

Note: with the defaults `tap_max_ms = 250` and `hold_ms = 500`, a stationary release between `251` and `499 ms` after the first poll emits no key gesture (neither `tap` nor `hold_start`), though MIDI Note On/Off still fires. Two fingers cancel the touch: a hold in progress ends, nothing else fires until the finger count returns to zero. There is deliberately no two-finger event. Once a touch has moved past `slide_threshold` it is a slide and never becomes a tap or hold.

Virtual rows (the scanned matrix is 7 rows by 15 columns, rows 0..6; virtual rows are never scanned):

| Row | Pad | Address |
| --- | --- | --- |
| 7 | Side Left | 0x08 |
| 8 | Front Left | 0x09 |
| 9 | Front Right | 0x0a |
| 10 | Side Right | 0x0b |

Virtual columns within each pad row:

| Columns | Meaning |
| --- | --- |
| 0..5 | Tap in zone `z` (col `z`) |
| 6..11 | Hold in zone `z` (col `6 + z`) |
| 12 | Slide step forward (zone index increasing) |
| 13 | Slide step back |
| 14 | Reserved, keep `XXX` (RMK no-op keycode) |

## Configuration

`ZoneConfig` (in `zones.rs`):

| Field | Default | Confidence |
| --- | --- | --- |
| `zones` | 3 (`ZoneConfig::even`), 1..=6 | (plan) |
| `bounds` | Equal width over 0..64; exclusive upper bounds, strictly ascending | (plan) |
| `reversed` | false; mirrors the strip (`64 - centroid`) so zone 0 and "forward" flip | (plan) |
| `settle_ms` | 30 | (estimate); the first position after a wake is rough (pad needs 20-30 ms after detection before INT, observed) |
| `hold_ms` | 500 | (estimate), counted from the first polled touched sample |
| `tap_max_ms` | 250 | (estimate), must stay below `hold_ms`, counted from the first polled touched sample |
| `slide_threshold` | 6 centroid units | (estimate) |
| `hysteresis` | 2 centroid units | (estimate) |

`validated()` clamps bad values instead of panicking. There is no minimum tap length: the pad's own debounce applies.

Where to edit:

- Zone layout per pad: `demo_configs()` in `zonekeys.rs`. The shipped values are demo defaults: six zones on the side pads, three on the front pads.
- Key bindings: rows 7..10 of layer 0 in `keymap.rs`, which is where the demo bindings are described (wheel steps on the side pads, media keys on Front Right). Layer 1 holds Transparent entries there, so the layer 0 bindings still apply under Fn.
- If a slide runs the wrong way on the keyboard, flip `reversed` for that pad. Do not change the keymap.
- The zone count is per pad, not per layer: two pad modes with different step sizes cannot be expressed yet.

## Measured limits (2026-12-01)

- A pad is read only after its INT edge, every 10 ms while touched, until 200 ms after release. A 12 s still hold kept its note. Position updates about 67 times a second during a swipe. (observed)
- A sleeping pad looks for a finger once per wake (about 112 ms light sleep, 179 ms deep sleep) and needs 3 consecutive detections plus 20-30 ms before INT. The shortest touch that registers is roughly 60 ms awake, 370 ms from light sleep (starts about 1 s after lift), and 570 ms from deep sleep (starts about 55 s after lift). (estimate; see `CT-P3` in [counter-test-protocol.md](counter-test-protocol.md))
- Consequences: the first tap after a pause may be missed. Timers start at the first poll after INT, so physical contact is longer than the counted time. A sleeping pad is never read, so zones cannot wake it sooner.
- A press and release 20 ms apart giving one wheel notch (rather than 0 or 2 under RMK repeat/acceleration) is untested. (open)
- Which end of each strip is zone 0, and whether "forward" points toward the front of the keyboard, is untested. (open)

## Hardware test procedure

Run with the RMK image flashed and an OS key tester open. `AT+PADZONE` is a one-shot dump (not a live stream); invoke it via `nu toolkit/mod.nu fw probe padzone` (or type `AT+PADZONE` in a serial terminal) after each gesture.

1. Run `nu toolkit/mod.nu fw probe padzone`. Expect `+PADZONE: injected=0 dropped=0 events=0`.
2. Wake Front Right first. Tap zone 0, 1, 2. Expect `+PADZONE: t=<ms> pad=fr zone=<z> kind=tap` each time, and play/pause, volume down, volume up in the tester.
3. Hold Front Right zone 2 for at least 0.6 s. Expect `hold_start`, then `hold_end` on release, mute held and released.
4. Slide on Side Left and Side Right slowly, then fast across the full length. Expect `slide_fwd` or `slide_back` lines, one per zone crossed, and wheel events. Note the direction; if wrong, flip `reversed`.
5. Slowly slide across Front Right while checking `AT+PADZONE` to find the zone 0/1 boundary, then rest a finger on that spot and rock slightly without moving across the 2-unit hysteresis band. Expect no extra steps.
6. Touch with two fingers. Expect no tap, and `hold_end` only if a hold was running.
7. Start a hold on Front Right zone 2 (the only pad zone with a hold binding in `keymap.rs`), then run `nu toolkit/mod.nu fw probe i2clease 2000`. Expect `hold_end` and no stuck key after the lease ends.
8. Hold Front Right zone 2 still for 12 s, release. Expect one `hold_start` and one `hold_end`.
9. Tap after a pause of about 5 s and of about 60 s. Note whether the tap is missed (expected for short touches, see limits).
10. Run `AT+PADZONE` again: `dropped` should stay 0, `injected` counts key events (a tap or a slide step is 2, each hold edge is 1), and `events` counts all recognized gestures. The log keeps the last 16 gestures, oldest first.
