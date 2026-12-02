# Status RGB LEDs

The four status RGB LEDs above the top key row (`LED 1..4`, left to right) on the HHKB Studio (`PD-ID100` rev A2, STM32L433RCT6) form a 4 × 3 multiplexed matrix on `GPIOA`, gated by `PA14`.

This spec comes from two sources: a disassembly of stock B0.09 `MAIN` (`out/mcu-stock.bin`, linked at `0x08008400`) and visual tests on one unit. Confidence tags follow [README.md](../README.md#confidence-tags) (`(read)` from stock firmware, `(observed)` visual reports with no meter readings, `(likely)`/`(open)` for untested hypotheses settled by [counter-test-protocol.md](counter-test-protocol.md)).

Select pins must not be driven push-pull (`HIGH` = on / analog = off); stock firmware drives both select and color pins open-drain only.

## Pinout

| Function | Pins | Stock pin mode | Level meaning | Source |
| --- | --- | --- | --- | --- |
| LED rail gate | `PA14` (also `SWCLK`) | Push-pull output, no pull, low speed | `HIGH` = rail on, `LOW` = rail off | (read) init `0x0800d8ca..0x0800d8d8`; on `0x0801779c`; off `0x0801782a` |
| Color, active-low | `PA8` = R, `PA9` = G, `PA10` = B | Open-drain alternate function, `AF1` (`TIM1_CH1..3`), no pull, low speed | Sinking current (`LOW` or PWM active) = color on; released = color off | (read) init `0x080176dc..0x08017706`; R/G/B order (observed) |
| LED select | `PA4` = LED 1, `PA5` = LED 2, `PA6` = LED 3, `PA7` = LED 4 | Open-drain output, no pull, low speed, `AF0` | `LOW` = LED selected (on); released (`ODR = 1`, Hi-Z) = off | (read) init `0x080176a4..0x080176da`, select `0x080178aa`, release `0x08017a32`; slot order: table `0x0801E278`; left-to-right placement (observed) |

Stock configures pins through a helper at `0x0801afbc(port, pinmask, mode)`, with the ChibiOS `PAL_MODE` encoding: bits `[1:0]` `MODER`, bit 2 `OTYPER`, bits `[4:3]` `OSPEEDR`, bits `[6:5]` `PUPDR`, bits `[10:7]` `AFR`. The selects use mode `5` (open-drain output). The colors use mode `0x86` (open-drain, `AF1`). Neither pin group is ever push-pull in stock, so a select pin can only pull its node low or let go of it. It cannot source LED current. (read)

Stock turns the rail on at boot and keeps `PA14` push-pull. It never gives `PA14` back to `SWCLK`. Returning `PA14` to `AF0` pull-down when the LEDs are off is this project's own policy, so that SWD stays usable after an RDP regression. The hardware does not require it.

## Stock multiplexer

A timer ISR at `0x0801784c` drives one LED slot at a time. Its 7-phase state machine runs `phase = counter mod 7` (`tbb` table at `0x08017888`), with `slot = counter_slot & 3`. (read)

| Phase | Action |
| --- | --- |
| 0 | Pull `select[slot]` `LOW` (`BSRR` reset half, `0x080178aa`). Compute fades and load the slot's duty. |
| 1 | Write the slot's R/G/B duty into `TIM1` `CCR1..3` (CIE lightness curve at `0x0801764c`, `CCR = v × ARR / 0xFFFF`). |
| 2, 3, 4 | Hold. |
| 5 | Write `CCR = 0` on all three channels. |
| 6 | Release `select[slot]` (`BSRR` set half, `0x08017a32`). Then `slot += 1`. |

Color current flows only while the slot's select is `LOW`. Phases 5 and 6 are separate because a `CCR` write only takes effect at the next `TIM1` update event. The color has to be fully off before the select is released, or the next slot would flash briefly in the previous slot's color.

The ISR's tick rate is not confirmed. A literal `1,000,000` next to the ISR pointer at `0x0801EB14` suggests a 1 MHz timer base with an unknown period.

Stock shutdown, `0x080177fc..0x0801782a`, runs in this order: stop the mux timer, release `PA4..PA7`, zero the duty table, stop PWM, then drive `PA14` `LOW`. (read)

## Hardware observations

These reports were made with the prober on USB power, `PA14` `HIGH`, and red on. The test code that produced them is gone, so the exact pin states cannot be reconstructed. (observed)

- `PA4=H, PA5=L, PA6=H, PA7=float` lit LEDs 1, 2, and 3, but not 4.
- `L, H, L, H` lit all four.
- One select push-pull `HIGH` with the other three `LOW` lit all four.
- One select push-pull `HIGH` with the other three floating lit exactly that one.
- Contradictory reports: "one `LOW`, others `HIGH`" was reported all-off twice and all-on once. "All floating" was reported all-on once.

The consistent reports show that pushing a select `HIGH` and pulling it `LOW` both light the LED. Only Hi-Z turns it off.

## Topology hypothesis

Both pin groups are open-drain sinks in stock. So each select most likely drives a high-side switch, a P-FET or PNP per LED. The switch's control node would be pulled up to an LED rail, so a released select means off and `LOW` means on. The RGB cathodes go to `PA8..PA10`. (likely)

If that LED rail sits above `VDD + |Vth|`, as it would with battery voltage or USB 5 V, then a select driven push-pull `HIGH` (3.3 V) still turns the switch on. That would explain the observations above. It also predicts several risks:

- "Push-pull `HIGH` = on" depends on the supply voltage and may dim or fail on low batteries.
- A color pin driven push-pull `HIGH` may leave enough voltage across a red LED to glow, and would back-feed current into `VDD`.
- Analog mode on a select pin drops 5 V tolerance, so the pin may clamp the pulled-up node. That clamping could cause a faint glow and injection current.
- `PA4` and `PA5` are believed to be `TT_a` pads (3.6 V tolerant) on the L433. A pull-up above 3.6 V would be out of their rating. That argues either for a rail at or below 3.6 V or for a different network. Check this against the STM32L433 datasheet (`DS11449`) and measure the select-node voltage with a multimeter before switching `PA4..PA7` to analog mode under `PA14 = HIGH`.

None of this is measured. The `adc`, `sel`, `bright`, `rail`, and `leak` tests settle it.

## Driver contract

This contract applies to the prober and to RMK. It matches stock and holds under every topology that stock itself works with. The current contract covers 8-color digital open-drain (`AF0`) output; `TIM1` PWM frequency, polarity, and CIE lightness curve parameters remain `(open)` for future dimming support.

### Pin modes

| Pin | Mode | On | Off |
| --- | --- | --- | --- |
| `PA14` | Push-pull output, no pull, low speed | `HIGH` | `LOW` |
| `PA8..PA10` | Open-drain output (`AF0`, `ODR` drives it) or open-drain `AF1` (`TIM1` PWM, parameters TBD); no pull, low speed | `ODR = 0` / PWM active | `ODR = 1` (released) / `CCR = 0` |
| `PA4..PA7` | Open-drain output, no pull, low speed, `AF0` | `ODR = 0` (`BSRR` reset bit) | `ODR = 1` (`BSRR` set bit) |

### Rules

1. Never configure `PA4..PA10` as push-pull.
2. Never put `PA4..PA7` in analog or input mode while `PA14` is `HIGH`. The off state is open-drain released.
3. When reconfiguring a pin, write its `ODR` level first, then `OTYPER`, `OSPEEDR`, `PUPDR`, and `AFR`, and `MODER` last, all inside one critical section. A pin must never pass through push-pull `HIGH` on the way.

### Enable

1. Configure `PA8..PA10` and `PA4..PA7` open-drain, released.
2. Drive `PA14` push-pull `HIGH`.

### Static mask (one color shared by every lit LED)

1. Release all colors.
2. For each select: `LOW` if its LED is lit, released otherwise.
3. Pull the active colors `LOW`.

Several selects may be `LOW` at once only while every selected LED shows the same color.

### Multiplexed frame (independent color per LED)

Use 1 ms slots, four per frame (a 4 ms frame, 250 Hz), driven from a dedicated hardware timer ISR in RMK so I2C and USB task jitter cannot skew slot dwell times. For each slot `k` in `0..4`:

1. Release all colors.
2. Pull `select[k]` `LOW`.
3. Pull `frame[k]`'s colors `LOW`. Skip this step for an off LED.
4. Hold for about 0.9 ms.
5. Release all colors.
6. Release `select[k]`.

Only one select is ever `LOW` in this mode. With `TIM1` PWM colors, set `CCR = 0` at least one full PWM period before step 6, as stock phases 5 and 6 do.

### Shutdown

1. Stop the mux.
2. Release `PA4..PA7`.
3. Release `PA8..PA10` (or set `CCR = 0` and stop PWM).
4. Drive `PA14` `LOW`.
5. Prober only, after waiting at least 5 ms: restore `PA14` to `AF0` pull-down (`SWCLK` reset state). Keep `PA4..PA10` open-drain released (do not switch `PA4..PA7` to analog until rail-off voltage is confirmed ≈0 V in `LED-1 adc`). `release_all()` in `crates/hhkb-studio-re-prober/src/led.rs` does this.
6. RMK at idle: keep `PA4..PA10` open-drain released and `PA14` `LOW`. Do not switch them to analog.

**Pin ownership.** `PA4..PA10` and `PA14` do not conflict with the key matrix (`PB10..PB15`, `PA15`, `PC0..PC4`, `PC6..PC15`), USB (`PA11`, `PA12`), the pad bus (`PB8`, `PB9`, `PB0..PB3`), or `USART2` (`PA2`, `PA3`). While the LED driver owns `PA14`, SWD clock is unavailable.

The contract is validated on hardware once the `odmux` counter-test passes on every power source. RMK should not take an LED driver until then.
