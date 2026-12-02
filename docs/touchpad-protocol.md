# Gesture touchpad protocol (`CY8C4014LQI-422`)

I2C bus topology, interrupt behavior, and EZI2C register map for the four HHKB Studio rim gesture pads, combining live captures (`captures/touchpads/`) with static analysis of PFU B0.09 (`mcu-stock.bin`, `tp1..4.cyacd`) and Infineon/Cypress vendor documentation.

Confidence tags follow [README.md](../README.md#confidence-tags) (`(observed)`, `(read)`, `(vendor)`, `(likely)`, `(estimate)`, `(plan)`, `(open)`). Pad code addresses refer to `tp4.cyacd`; STM32 addresses refer to `out/mcu-stock.bin`.

Vendor documents cited: PSoC 4000 datasheet 001-89638 Rev *L; PSoC 4000 Architecture TRM 001-89309 Rev *F; PSoC 4000 Registers TRM 001-90002 Rev *F; PSoC 4 SCB component datasheet 002-20171 Rev *C; Bootloader/Bootloadable component datasheet 001-92648 Rev *A; AN85951 CapSense design guide Rev *Z; AN86526 PSoC 4 I2C bootloader Rev *H.

## Bus topology and pad mapping

All four pads share hardware **`I2C1` (AF4)** on the STM32L433RCT6 with external pull-ups (likely):

- **`PB9`** `I2C1_SDA`, **`PB8`** `I2C1_SCL`. Stock's one-shot `i2c_init` (`0x08017420`) sets both to AF4 open-drain with no pull. (read)
- Stock also uses `I2C1` for an EEPROM at 7-bit `0x54` (8-bit `0xA8`, write-protect on `PB7`), so the pads are not alone on the bus. (read; not seen on hardware)
- **`PB0..PB3`** per-pad active-low `INT` lines, idle `1`. The pad drives `INT` (`P3.2`, open-drain) low only inside its event-publish routine `0x3c4c`. It releases it at the first of:
  1. the STOP of **any** I2C transaction addressed to that pad, read or write (SCB interrupt handler, `0x2e48 bl 0x30f8(1)`); (read)
  2. 20 iterations of the main-loop dispatcher (`0x3988..0x39ae`), roughly one scan pass. If `INT` is still low at that point, the pad also **clears its gesture state** (`0x200000b0..b7` zeroed). (read)
- Consequence (read): with no host reads, a finger held perfectly still re-emits touchdown (`0x09`) every 20-30 ms for as long as it is held, because each unread event is discarded and the touch is re-detected. That is the 31-35 Hz pulse train in `clockwise.csv`. With a host that reads after each `INT`, a still finger produces one `INT` at touchdown and nothing more until it moves or lifts. (to be confirmed on hardware, see `CT-P2`)
- Measured low-pulse widths: `PB3` 4-6 ms, `PB0` and `PB2` 7-9 ms, `PB1` 14-16 ms. (observed) These widths are one scan pass of that pad (see "Scan, gesture, and timing"). (likely)

| Index | Physical Pad | FFC | `INT` Pin | 7-bit Addr | Stock 8-bit | Image | Pad ID (`0x06`) | Electrodes | Confidence |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | **Side Left** | `S-L` | `PB2` | `0x08` | `0x10` | `tp1.cyacd` | `0x12` | 12 | pin, addr, ID, and image observed |
| 1 | **Front Left** | `F-L` | `PB3` | `0x09` | `0x12` | `tp2.cyacd` | `0x22` | 10 | pin, addr, ID, and image observed |
| 2 | **Front Right** | `F-R` | `PB1` | `0x0a` | `0x14` | `tp3.cyacd` | `0x32` | 13 | pin observed; addr read; image likely |
| 3 | **Side Right** | `S-R` | `PB0` | `0x0b` | `0x16` | `tp4.cyacd` | `0x42` | 12 | pin, addr, ID, and image observed |

- Pad name to `INT` pin comes from `AT+WATCH=PB0,PB1,PB2,PB3` during a clockwise travel `Side Right -> Front Right -> Front Left -> Side Left` ([clockwise.yml](../captures/touchpads/clockwise.yml)). (observed)
- `INT` pin to I2C address comes from the stock tables at `0x0801E0A8` and `0x0801E0B8` (`PB2/0x08`, `PB3/0x09`, `PB1/0x0a`, `PB0/0x0b`). (read) `0x08` (ID `0x12`), `0x09` (ID `0x22`), and `0x0b` (ID `0x42`) have been read on hardware (2026-12-01); `0x0a` (`tp3`) is inferred from ID order. (observed for `0x08`/`0x09`/`0x0b`; likely for `0x0a`)
- Nothing inside an image ties it to an address: the 7-bit address is the byte at flash `0x127F`, which lies in the bootloader area and is in no `.cyacd`. (read)
- The config words `0x0140`/`0x012c`/`0x0168`/`0x012c` (320/300/360/300) are default finger-capacitance inputs overwritten at once by `reg 0x08 × 10` (`0x1e46..0x1e52`), so they have no effect at run time. (read)

### Electrode pin orders (`CapSense_FLASH_IO_STRUCT`)

(read)

- **`tp1` (`S-L`, 12).** `P1.0, P0.7, P0.6, P0.5, P0.3, P1.3, P1.4, P2.0, P1.7, P1.6, P1.5, P0.1`
- **`tp2` (`F-L`, 10).** `P0.6, P0.5, P0.3, P1.3, P1.4, P1.5, P1.6, P1.7, P2.0, P0.0`
- **`tp3` (`F-R`, 13).** `P0.1, P0.0, P1.7, P2.0, P1.6, P1.5, P1.4, P1.3, P0.3, P0.5, P0.6, P0.7, P1.0`
- **`tp4` (`S-R`, 12).** `P1.0, P0.7, P0.6, P0.5, P0.3, P1.3, P2.0, P1.4, P1.5, P1.6, P1.7, P0.0`

The two side pads share only the first six electrodes; the PCB wiring is not a plain mirror. (read)

### Differences between the four images

(read) `tp2`, `tp3`, and `tp4` are the same build at the same addresses and differ in 208-299 bytes. `tp1` is the same program with a 116-byte insertion, so every later address in `tp1` is shifted (by `+0x58` around the I2C code, `+0x74` in the data tail). Aligned by function, 150 of its 161 functions are identical to `tp4` apart from relocation.

What actually differs, `tp1`/`tp2`/`tp3`/`tp4`:

| Item | `tp1` (`S-L`) | `tp2` (`F-L`) | `tp3` (`F-R`) | `tp4` (`S-R`) |
| --- | --- | --- | --- | --- |
| Electrodes | 12 | 10 | 13 | 12 |
| `reg 0x08` default | `0x18` | `0x23` | `0x23` | `0x18` |
| Low end zone (raw centroid) | `< 170` | `< 136` | `< 105` | `< 113` |
| High end zone (raw centroid) | `> 3998.57` (a double compare, i.e. `>= 3999`) | `> 3960` | `> 3991` | `> 3983` |
| Movement threshold for `0x05` | 170 | 204 | 157 | 170 |
| Electrodes on before gestures freeze | more than 3 | more than 4 | more than 4 | more than 3 |
| Bootloadable app version (row 255 `0x16..0x17`) | `0x1200` | `0x2200` | `0x3200` | `0x4200` |

- `tp1` carries two extra soft-float compare helpers (`0x15c4`, `0x15ec`) used only for its high end-zone test; its end zones are asymmetric (170 counts at the low end, about 97 at the high end) where the others are symmetric. (read)
- The I2C slave, sleep, power-state, `INT`, bootloader-entry, and register-layout code is byte-identical in `tp2..4` and instruction-identical in `tp1`. `tp1` has no special bus behavior. (read)
- For `tp2..4` the end zone is `floor(4096 / (3n))` and the movement threshold `2 x floor(4096 / (2n))` for `n` electrodes; that is a fit over three points. (likely)

## Silicon and flash layout

- **Header.** All four `.cyacd` images share silicon header `0A48119A0000`, array `0`, 64-byte rows, with valid row and image checksums. (read) The record format, row checksum and header checksum type match Bootloader datasheet 001-92648 pp.26-27. (vendor)
- **Chip.** Cypress **CY8C4014LQI-422** (24-pin QFN, PSoC 4000, Cortex-M0 at 16 MHz, 16 KiB flash = 256 x 64 B rows, 2 KiB SRAM, supply 1.71-5.5 V, `XRES` on pin 24 with an always-on internal pull-up). (vendor: datasheet 001-89638 Rev *L; Rev *B's "128-byte rows" is corrected to 64 in Rev *L) Silicon ID `0x0A48119A`, rev `0x00` are read from the header; no fetched document maps that ID to the part. (read; mapping open)
- **Bootloader.** Rows `0..73` (`0x0000..0x127F`, 4,736 B). Not included in `.cyacd`. (read)
  - **Per-pad I2C address.** A byte in bootloader flash at **`0x0000127F`**, read by the app. All four apps initialize `SCB0` to `0x08` and then call `EZI2C_EzI2CSetAddress1(*(const uint8_t *)0x0000127F)` at startup. (read) For a few instructions after a pad reset, every pad answers `0x08`, because the SCB is enabled (`0x359c`) before the address is applied (`0x35a6`). (read; harmless unless a pad resets mid-transfer)
- **Application.** Starts at row `74` (`0x1280`), ROM vector table at `0x1280` (SP `0x20000800`, reset `0x3111`, NMI and HardFault both `0x306d`, a `b .` self-loop at `0x306c`), relocated to SRAM `0x20000000` at startup. Interrupts used: WDT IRQ 4 (vector `+0x50`), SCB0/EZI2C IRQ 5 (`+0x54`), CSD CapSense IRQ 7 (`+0x5C`), TCPWM0 IRQ 8 (`+0x60`), all at NVIC priority 3. (read; IRQ numbers vendor: Architecture TRM Table 5-2, whose Table 5-1 misprints the IRQ 8 offset as `+0x52`) No GPIO interrupt is enabled, so `SDA`, `SCL` and `INT` are not wake inputs. (read)

  | Image | Last app row | Size |
  | --- | --- | --- |
  | `tp1` | `253` (scatter source ends in row 254) | 11,584 B declared |
  | `tp2` | `251` | 11,392 B |
  | `tp3` | `252` | 11,456 B |
  | `tp4` | `252` | 11,456 B |

  `tp1` declares 11,584 B because its zero-init scatter source ends 8 bytes into row 254; rows 252 and 254 are all zero and its last non-zero byte is `0x3F7B`. (read)
- **Metadata.** Row `255` (`0x3FC0..0x3FFF`, 64 B). Field names come from the PSoC 4 Bootloader datasheet 001-92648 pp.20-21 (vendor), values from `tp1..4.cyacd` (read):

  | Offset | Vendor field | Stock value |
  | --- | --- | --- |
  | `0x00` | Bootloadable application checksum (2's complement of the byte sum) | `0xCD`/`0x02`/`0x06`/`0x9C` |
  | `0x01..0x04` | Application start routine address | `0x1351` (`tp1`), `0x134D` (`tp2..4`) |
  | `0x05..0x06` | Last bootloader row | `73` |
  | `0x09..0x0C` | Application length | `0x2D40`/`0x2C80`/`0x2CC0`/`0x2CC0` |
  | `0x10`, `0x11` | Active application, verification status | `0`, `0` |
  | `0x12..0x13` | **Bootloader** application version | `0x0001` (all four; mirrored to regs `0x0A..0x0B`) |
  | `0x14..0x15` | Bootloadable application ID | `0` |
  | `0x16..0x17` | **Bootloadable** application version | `0x1200`/`0x2200`/`0x3200`/`0x4200`; the high byte (`0x17`) is the pad ID in reg `0x06` |
  | `0x18..0x1B` | Custom ID | `0` |

- The stock `app_entry` (`0x1351` for `tp1`, `0x134D` for `tp2..4`) points at a stub that sets SP, runs scatter-load, and jumps to the runtime entry, rather than the vector-table reset entry (`0x3169`/`0x3111`). (read)
- **Bootloader protocol.** Disassembled from PFU's STM32 bootloader and observed on Front Left (`0x09`) for entry and first `Enter`; see [pad-flasher.md](pad-flasher.md) for the packet format (`01 <cmd> <len16 LE> <data> <sum16 LE> 17`, commands `0x31..0x3C`) and open items. (read; observed)

## Wire transaction and EZI2C register map

Each pad exposes a single **32-byte RW EZI2C buffer** (`0x00..0x1F`, SRAM `0x20000128`). (read) Reads use a 1-byte register-select write followed by repeated-START read (`WRRD`). (observed)

- A write's first byte sets the offset; an offset of `0x20` or more is NACKed (`0x2d42..0x2d48`). The whole buffer is host-writable. (read)
- A read starts at the **last written offset**, not where the previous read ended, and returns `0xFF` for every byte past `0x1F` (`0x2e62..0x2ede`). A 16-byte read from `0x17` therefore returns `0x17..0x1F` then seven `0xFF`. (read)
- A read longer than 8 bytes is not atomic: the slave preloads 8 bytes into its TX FIFO at the address match and fetches the rest later, so a 13-byte frame from `0x11` can pair an older event (`0x17..`) with a newer position. (read)
- Host writes are not handled per register. Once per scan pass (main-loop phase 4, `0x3906..0x3984`), the pad sums bytes `0x00..0x0F`; only if the sum changed does it act on regs `0`, `4`, `7`, `8`. A write that leaves the sum unchanged, or any write to `0x10..0x1F`, does nothing. In power state 0 phase 4 never runs, and in sleep states it runs only after the next wake. (read)
- Stock B0.09 reads **16 bytes from `0x17`** at `0x08016c42` (2.4 s timeout), which runs past `0x1F`. (read) Stock writes `0x00`, `0x01`, `0x07` (values 0, 4, 5, 7), `0x08`, `0x09`, and any register on a host command. The scale write goes through `0x0801689c -> 0x080167e4`; for pads 1 and 2 (F-L, F-R) the value is first multiplied by a float constant. (read; see [Stock STM32 handling of the pads](#stock-stm32-handling-of-the-pads))
- Reading **13 bytes from `0x11`** (`0x11..0x1D`) returns touch presence, active electrode count, raw electrode bitmask, live scaled centroid, and event fields in a single transfer. (observed, `sr-0b-live.yml`)

| Offset | R/W | Default | Meaning | Confidence |
| --- | --- | --- | --- | --- |
| `0x00` | RW | `0x00` | Control flags, copied to `0x20000074` in phase 4. Bit 1 lets a held touch become a swipe start (`0x05`) after more than 25 ticks without moving (`0x381a`). Other bits not traced | read; other bits open |
| `0x01..0x02` | RW | `0x0040` (64) | Output position scale (`u16` LE). `reg 0x15 = trunc(raw × scale / 4096)` with raw `0..4096`. The pad latches the scale only when it publishes an event (`0x3b6a..0x3b74`), so a host write takes effect at the next event. Values above 32767 overflow the signed result | read; scale 64 observed |
| `0x03` | RW | `0x02` | Direction base (`+1` when `delta <= 0`, `+2` when `delta > 0`) | read |
| `0x04` | W | `0x00` | **Bootloader entry:** writing `0xAA` calls `Bootloadable_Load()` (`0x20000064 = 0x40` + `SYSRESETREQ`); see [pad-flasher.md](pad-flasher.md) | read; observed on `0x09` |
| `0x05..0x06` | R | `0x00, 12/22/32/42` | `0x05` from flash `0x3FD6` (`0x00`), `0x06` from `0x3FD7`, the high byte of the bootloadable application version. Restored on every applied write | read; field names vendor |
| `0x07` | RW | `0x00` for ~1.2 s after reset, then `0x02` | Power state; the pad mirrors its own transitions here (`0x3af4`). See below | read |
| `0x08` | RW | `0x18` (side) / `0x23` (front) | **Finger-capacitance input of the CapSense auto-tuner** (`×10`). A changed value triggers a full CapSense re-init and retune. See below | read |
| `0x09` | RW | `0x3C` (60) | Light-to-deep sleep: number of state-2 wake cycles divided by 8 (`reg9 × 8` cycles, about 54 s at the default). See below | read |
| `0x0A..0x0B` | R | `0x0001` | Bootloader application version from flash `0x3FD2..0x3FD3`, identical on all four pads | read; field name vendor |
| `0x0C..0x10` | - | `0x00` | Reserved (covered by `0x00..0x0F` write-detection sum) | read |
| `0x11` | R | live | CapSense widget active bitmask (bits `0..2`; `0x01` = finger down) | read; observed |
| `0x12` | R | live | Active electrode count | read |
| `0x13..0x14` | R | live | **Raw active electrode bitmask (`u16` LE)** (10-13 bits) | read; observed |
| `0x15..0x16` | R | live | **Live scaled centroid position (`i16` LE)**, `0` when not touched | read; observed |
| `0x17` | R | event | Event ID, see below | read |
| `0x18` | R | event | Direction (`reg3 + 1` or `reg3 + 2`, so `0x03`/`0x04` at default) | read; observed |
| `0x19` | R | `0x00` | Always `0` | read |
| `0x1A..0x1B` | R | event | Scaled event position (`i16` LE), with quirks below | read |
| `0x1C..0x1D` | R | event | Scaled event delta (`i16` LE) | read |
| `0x1E..0x1F` | - | `0x00` | Unused tail of the 32-byte buffer | read |

Regs `0x11..0x16` are rewritten on every scan pass; `0x17..0x1D` only when an event is published. (read)

### Register `0x07` (power state)

Values `0x03`, `0x01`, `0x02` have been observed (deep sleep, active, light sleep). (observed) Handling, from `0x39c0`, `0x3a04` and `0x3aec` (read; corrected where it differs from the earlier summary):

| Value | Meaning |
| --- | --- |
| `0` | Boot state: no scanning and no register processing until the 10 ms tick counter passes 120 (about 1.2 s), then CapSense init and state 2. Stock writes `0` to all pads at every STM32 boot |
| `1` | Active: scans back to back, no deep sleep, WDT reset disabled (`0x3b0c`). Drops to 2 once the pad has been idle for more than 100 ticks (about 1 s, `0x3a52`). Entered automatically on every detected touch |
| `2` | Light sleep: one full scan per WDT wake, 120 ms nominal (about 112 ms measured). Drops to 3 after `reg9 x 8` wakes |
| `3` | Deep sleep: one full scan per WDT wake, 192 ms nominal (about 179 ms measured). Never leaves on its own except by touch |
| `4` | No scanning at all, WDT wake every 500 ms nominal. A touch cannot wake it; only a host write leaves it. Stock uses it on USB suspend and before MCU sleep |
| `5` | Full CapSense re-init and retune, then state 2. Stock uses it on USB resume |
| `6` | **Trap.** WDT reset disabled, WDT interrupt masked, then deep sleep in a loop that exits only when `reg 0x07` reads `0` (`0x39e0..0x39e8`). Nothing can wake the CPU to process that write, so the pad is lost until power is removed, and any later transfer addressed to it stretches `SCL` forever. Never write `6` |
| `7` and up | Scan continuously with no sleep and no timeout, keeping the previous WDT and clock settings, until a touch sets state 1. Stock writes `7` to all pads just before its "mode 2" reboot into PFU's bootloader |

The WDT reset is armed (`WDT_DISABLE_KEY = 0`, `0x3b3e`) only in states 2, 3 and 4; it is disabled at boot (`0x3118`), in state 1 and in state 6. (read; register semantics vendor: Registers TRM `WDT_DISABLE_KEY` "disables WDT reset when equal to `0xACED8865`", `WDT_MATCH` "two unserviced interrupts will lead to a system reset")

### Register `0x08` (finger capacitance)

(read)

- Written by the pad only once, at boot (`0x3590`, `0x18` or `0x23` per image); afterwards only the host changes it. (read)
- When phase 4 sees the sum change and `reg 0x08` differs from the last applied value (`0x396c..0x3980`), the pad runs `0x2898` then `0x2868`: CapSense data-structure init, auto-tune, IDAC calibration of all sensors, baseline and status init. The same routine runs at boot and in state 5. (read)
- Inside init, `fingerCap = reg8 × 10` (`0x1e46..0x1e52`). The auto-tuner (`0x325c`) turns it, together with the calibrated maximum IDAC and the sense-clock divider, into a **scan resolution** of 6..16 bits and a signal-per-finger figure `sigPFC`, chosen so the expected finger signal is 50..100 counts (100..200 for large sensor capacitance). `sigPFC` seeds the finger threshold, the noise threshold (half), and the hysteresis (one eighth). (read)
- A larger value means a lower resolution, a shorter scan, and (by inference) lower sensitivity. About one bit of resolution per doubling. (likely)
- No clamp. `0` gives resolution 16 and `sigPFC = 0`; `0xFF` gives `fingerCap = 2550`. What either does to touch detection is not decidable from the code, because the noise envelope adapts at run time. (open)
- The applied copy starts at `0`, so the first sum change after boot (the pad's own `reg 0x07 = 2`) forces a second full init. A pad therefore tunes twice after power-up. (read)
- How long the pad is unresponsive during a retune is not known; four IDAC calibration passes run, with short interrupt-masked windows. (open) The physical unit (probably femtofarads, so `0x18` = 0.24 pF) is an estimate. (estimate)
- Why the front pads use `0x23` and the side pads `0x18` is not explained by electrode count. (open)

### Register `0x09`

Raising `reg 0x09` does **not** remove first-touch wake latency:

- Active to light sleep (state 2) is a hard-coded tick count (`cmp #0x64` at `0x3a52`). `0x09` is not involved. (read)
- `0x09` is used only in state 2 (`0x3a5a`): the pad counts its state-2 wakes and moves to deep sleep (state 3) on the wake after `reg9 × 1000 / 125` = `reg9 × 8` = 480 at the default. That is 57.6 s nominal or about 54 s at the measured 111.6 ms wake period. It counts wakes, not seconds. (read)

### Event IDs (`0x17`) and the gesture machine

(read) Gesture state byte `0x200000b0`, event fields `0x200000b1..b7` copied to `0x17..0x1D` (`0x3c4c`). Gesture switch at `0x374e`.

| Event | When |
| --- | --- |
| `0x09` touchdown | Touch debounced and held for more than 3 ticks (20-30 ms) in gesture state 0 (`0x3778`) |
| `0x05` swipe start | The centroid has moved more than the movement threshold (170 raw on `tp4`, about 2.7 units at scale 64) since touchdown **or since the last I2C STOP to this pad**; or, with `reg 0x00` bit 1 set, the touch has been held more than 25 ticks |
| `0x06` drag | Each scan pass in the drag state when the scaled movement since the last I2C STOP is non-zero; plus the end-zone auto-repeat below |
| `0x07` release | One pass after the finger lifts |
| `0x0B` | **Unreachable.** Only gesture state 2 emits it and nothing ever stores state 1 or 2 |

- **Every STOP addressed to the pad copies the current centroid into the delta reference** (`0x2e4e..0x2e54`). A host that polls often therefore suppresses swipe events: at a 10 ms poll a swipe slower than about 17 raw counts per ms never leaves `0x09`, and `0x06` deltas measure movement since the previous transaction. (read)
- **End-zone auto-repeat.** In the drag state, when the raw centroid enters the low or high end zone (table above) and the swipe did not start there, normal `0x06` publishing pauses. One tick later the tick interrupt publishes `0x06` with delta `-1` and direction `reg3 + 1` (low end) or delta `+1` and direction `reg3 + 2` (high end), then repeats every 24 ticks (240 ms) while the finger rests (`0x3092..0x30d2`). (read)
- **Multi-touch freeze.** When more electrodes are on than the image limit, or the on-electrodes are not contiguous, the gesture machine is frozen for that pass (state 13, then restored); no events are published but regs `0x11..0x16` keep updating and the pad stays in power state 1. (read; consistent with `sr-0b-live.yml` 6073-6598)
- **Payload quirks.** `0x09` is published before the touchdown position is stored, so its `0x1A..0x1B` carry the previous gesture's position. The publisher scales the stored position and delta in place, so each later event divides an already-scaled value again; after a swipe, `0x07` shows about `0`. (read)
- A capture shows `09 -> 05 -> 06 ... -> 07`. (observed)

### Observed behavior (`sr-0b.yml`, `sr-0b-live.yml`, Side Right `0x0b`)

- **Centroid (`0x15..0x16`).** One swipe ran `8 -> 60` at default scale 64. (observed)
- **Raw mask (`0x13..0x14`).** That swipe started at mask `0x0006`. Value `0` and bit 0 appear only in later touches. (observed)
- **Two fingers.** Simultaneous top and bottom touches appear as two disjoint bit clusters, e.g. `mask = 0x0186` (`bits 1..2` + `bits 7..8`, gap `bits 3..6`). (observed) The centroid follows only the strongest cluster and the gesture machine freezes (see above). (read) Pinch/chord detection in RMK is `(plan)`.
- **Misaligned frames.** Shifted frames start with `0x11` followed by regs `0x17..0x1F` then `0xFF` (seen 12 times in `sr-0b-live.yml`). (observed) This fits a read that started at an earlier offset `0x17` with `0xFF` fill past `0x1F`. (likely)
- **Truncated frames.** `sr-0b.yml` has three truncated frames that can start with a valid `0x00`/`0x01` and pass a `buf[0] > 0x07` guard. (observed) Drivers must validate frame completeness and alignment, not just byte 0.
- **Asleep pad.** In the `sr-0b.yml` capture (taken before `i2c.rs` raised its stretch wait to 1 s), an asleep pad alternated NACK and TIMEOUT. (observed) The pad itself stretches `SCL` rather than NACKing; the older ~10 ms bit-bang wait sampled `SDA` high while `SCL` was still stretched and reported NACK. Current `crates/hhkb-studio-re-board/src/i2c.rs` waits up to 1 s (`STRETCH_LIMIT`); see [i2c-lease.md](i2c-lease.md).
- **Bootloader safety.** Never write `0xAA` to register `0x04` during normal operation or probing. (read)

### Observed with the RMK driver and the console (2026-12-01)

- **Held finger.** A touch on Side Right held for 11.9 s (still, a small shift, still again) gave one Note On, no Note Off until the lift, and about 1,200 reads with no bus error. Capture: `captures/touchpads/sr-hold-swipe-midi.txt`. (observed)
- **Position update rate.** A 0.82 s full-length swipe produced 55 distinct controller values, so the live centroid changes at least 67 times a second under 10 ms polling. (observed) The values ran 3 to 125 on the 0..127 scale, i.e. centroid about 1 to 62.
- **Sleep timeline.** After a swipe, `reg 0x07` on Side Right read `0x02` at 11 s and 37 s and `0x03` at 56 s and later. That fits the `reg9 × 8` wake count (about 54 s predicted). Read attempts every 10 to 15 s did not postpone deep sleep. Capture: `captures/touchpads/sleep-timeline-sr.yml`. (observed)
- **Taps on a sleeping pad.** Six quick double taps gave no `INT` edge in a 60 s watch; slow swipes on the same pads gave bursts of 32 to 130 pulses. (observed) This fits the three-scan debounce at one scan per wake.
- **Pad order confirmed.** In normal typing orientation, swipes on Side Right, Front Right, Front Left, and Side Left produced bursts on `PB0`, `PB1`, `PB3`, and `PB2` in that order. (observed)
- **Front Left (`0x09`) read for the first time.** `reg 0x06 = 0x22`, `reg 0x07 = 0x03`, `reg 0x08 = 0x23`, `reg 0x09 = 0x3c`. (observed) The read was taken in deep sleep through the console bus that waits out clock stretching; four such reads in a row succeeded and none jammed the bus.
- **Front Left reads `0x00..0x04` as zero**, where Side Right and Side Left read `00 40 00 02 00`. Stable over four reads. Not explained: either that pad's scale and direction registers really are zero, or the first bytes of a read from deep sleep are not valid. (open)
- **Direction `0x01`** appears in `reg 0x18` with a release event (`0x07`). Its meaning is unknown; the frame parser accepts it. (observed)

## Pad I2C slave behavior

All items in this section are `(read)` unless tagged otherwise. Here `SCB` refers to Cypress's Serial Communication Block (`SCB0`), not ARM's System Control Block. The `SCB` interrupt handler at `0x2c7c` is Cypress's EZI2C "clock stretching" handler for SCB IP v1, compiled almost line for line from the vendor source; the bare-metal setup is in `0x2f58`. (read)

- **Configuration.** `SCB_CTRL = 0x100` (`EC_AM_MODE = 1`, externally clocked address match, the only mode that works in deep sleep), `SCB_I2C_CTRL = 0x40000800` (slave, general call ignored, all automatic ACK/NACK bits `0`). The address is ACKed only by the handler (`I2C_S_CMD = ACK` at `0x2eb0`). (read; bit meanings vendor: Registers TRM 6.1.1 and 6.1.3, Architecture TRM 15.2.7.1 and Table 15-9)
- **The I2C wake interrupt is never enabled.** `INTR_I2C_EC_MASK` is only ever written `0` (`0x2f96`, `0x2d04`). An address match cannot wake the pad from deep sleep. (read)
- **Stretch on a sleeping pad.** With `EC_AM_MODE = 1` and `S_NOT_READY_ADDR_NACK = 0`, the slave "executes clock stretching and waits until the device wakes up and ACKs the address" (Architecture TRM 15.2.7.1 and 15.2.8). (vendor) Since the address cannot wake the CPU, `SCL` stays low from the address byte until the pad's next WDT wake: up to about 112 ms in state 2, 179 ms in state 3, and roughly 470 ms in state 4. The handler then ACKs at once, because the deep-sleep routine `0x2ae8` restores interrupts right after `wfi`. (read and vendor; exact release timing likely) The documented hardware wake time is 35 µs (datasheet SID50), so long stalls are the pad's wake schedule, not silicon. (vendor)
- **Every other stretch is ended by the handler.** Address ACK, manually ACKed write bytes when fewer than 8 remain, a full RX FIFO in auto-ACK mode, and an empty TX FIFO during a read (refilled 8 bytes at a time). The vendor documents no slave-side timeout or automatic release. (read; vendor: Registers TRM 6.1.3, SCB datasheet p.80 footnote 7)
- **No bus check before deep sleep.** States 2, 3, and 4 enter deep sleep after every pass (`0x3aac -> 0x2ae8`) without checking whether a transfer is in progress, and without stopping the SCB clock. A transfer that overlaps the end of a wake window is frozen until the next wake. (read; freeze behavior likely)
- **Vendor-documented lock-up.** For PSoC 4 devices other than 4100/4200 (this includes the 4000), "the Component clock must be disabled before calling `SCB_Sleep()`, and then enabled after calling `SCB_Wakeup()`; otherwise, the SCL will lock up after wakeup from Deep Sleep" (SCB component datasheet 002-20171 Rev *C pp.56 and 86). The stock pad firmware does not do this: `0x2ae8` touches no clock divider. (vendor; read)
- **No recovery inside the pad.** There is no I2C timeout anywhere in the image (every SCB access lies in `0x2c8c..0x3028`). The only self-recovery is the WDT reset, armed only in states 2, 3 and 4, which helps only if the CPU itself hangs. A fault enters the `b .` loop at `0x306c`; in states 0 and 1 nothing would ever reset it. (read)
- **Bus-error and arbitration-loss path** (`0x2c9a`). Disables and re-enables the SCB and returns to idle without ACKing. A source of NACKs, not of stuck lines. (read; "no interrupt storm" is likely)

## SCL bus jam (2026-12-01)

**What happened.** A custom firmware polled all four sleeping pads over hardware `I2C1` at 400 kHz, abandoning any transfer after 5 ms. Shortly after, a pad held `SCL` (`PB8`) low indefinitely: it stayed low with the STM32 reset into a build that leaves the pins as inputs, all four `INT` lines were high, and only removing power cleared it. After the driver was changed to read a pad only after its `INT` edge, with 50 ms timeouts, 4,974 consecutive reads succeeded. (observed)

**Best explanation (likely, low-to-medium confidence).** The pad that jammed had a transfer cut off in the middle, then entered deep sleep with its SCB mid-transaction and its clock still running, the combination the SCB datasheet warns locks `SCL` after wake-up. The pad CPU then keeps running and servicing its WDT, so no WDT reset ever comes, `INT` stays high, and only a power cycle clears the SCB. It fits every observation, and it explains why the INT-gated driver works: a pad that has just raised `INT` is in power state 1, which never deep-sleeps, so no transfer can straddle a sleep entry. Stock firmware addresses sleeping pads only a handful of times per boot or suspend, with timeouts of 1.5-6 s, and never abandons a stretch.

**Alternatives, judged less likely:**

- **Power state 6** (read): exactly the observed signature, but it needs a host write of `6` to `reg 0x07`. The firmware running at the time only issued register-select-plus-read transfers, and stock never writes `6`.
- **Pad CPU stopped in the fault loop `0x306c`** (read): would also give an endless stretch, but a sleeping pad (state 2 or 3) has the WDT reset armed and would reset itself within about three wake periods.
- **A bounded stretch misread as permanent.** Ruled out, the line stayed low across an STM32 reset and indefinitely.

**What would confirm it.** While a jam is present, slowly swipe each pad and watch `PB0..PB3`. If all four still pulse `INT`, every pad CPU is alive and the jam is an SCB lock (the best explanation). If one pad never pulses, that pad's CPU is stopped (state 6 or a fault) and it is the culprit. See CT-P1 in [counter-test-protocol.md](counter-test-protocol.md). A deliberate abandoned-transfer generator (CT-P8) would reproduce it.

**Recovery.** The STM32 cannot reset or power-cycle a pad (see [hardware.md](hardware.md#secondary-subsystems)). Writing `0xAA` to `reg 0x04` resets a pad only over a working bus. The only recovery is to remove power: unplug USB for about 5 s with no batteries fitted.

## Rules for a pad driver (STM32 side)

Each rule states its basis. They apply to stock pads; a custom pad firmware could lift some of them.

1. **Address a pad only when it is known to be awake.** After its `INT` falling edge, while a finger is known to be on it, or within about 1 s of its last reported touch. Every event is published after the pad has set power state 1 (`0x3774`, `0x3738`), and state 1 never deep-sleeps until 100 ticks of idle (`0x3a52`). (read; the 4,974-read run is consistent, observed)
2. **Never abandon a transfer while `SCL` is held.** For an awake pad 50 ms is ample. If a sleeping pad must be addressed (boot configuration, a `reg 0x07` write), allow at least 600 ms per transfer (state 4 wakes every 500 ms nominal, and the ILO is only good to about +-60 % uncalibrated, Architecture TRM 8.2.2) and do not issue the next transfer early. Stock uses 160 ms to 6 s and never gives up after a few ms. (read; vendor)
3. **After any failed transfer,** wait for `SCL` to go high, clock `SCL` up to 9 times until `SDA` is high, then send STOP before the next START. Standard I2C practice; the PSoC documents do not describe it. (likely)
4. **Read with a register-select write plus repeated START,** keep `offset + length <= 0x20`, and expect `0xFF` beyond `0x1F`. Validate every frame: reads over 8 bytes are not atomic. (read)
5. **One transaction at a time.** A stretching pad blocks the whole bus, including the stock EEPROM at `0x54`. (read)
6. **Every transaction releases `INT` and resets the swipe reference.** A driver that wants `0x05`/`0x06` events should read once per `INT`; a driver that polls should use the live centroid `0x15..0x16`. (read)
7. **Writes.** Only `0x00..0x0F` act, once per scan pass, and only if their byte sum changes. Never write `6` to `0x07` (lost until power-off) or `0xAA` to `0x04` (bootloader); avoid `4` (touch can no longer wake the pad). (read)
8. **Prober bit-bang commands** (`AT+SCAN`, `AT+READ`, `AT+WRRD`, `AT+REGWATCH`, `AT+I2CWATCH`) now wait up to 1 s per clock (`STRETCH_LIMIT` in `crates/hhkb-studio-re-board/src/i2c.rs`; see [i2c-lease.md](i2c-lease.md)). Still avoid `AT+SCAN` while all four pads are asleep (`1450 ms` `T_op` can be exceeded by four sequential stretches), and keep a finger on the pad when running continuous watches (`AT+REGWATCH`/`AT+I2CWATCH`) so it stays in state 1.

## Stock STM32 handling of the pads

(read; details in [stock-firmware.md](stock-firmware.md#gesture-pads))

- Touch data is read only after the pad's `INT` falling edge: one worker thread per pad blocks on a semaphore that only that pad's `EXTI` callback signals. There is no timer poll. (read)
- Some edges are swallowed without a read while a key is held or was pressed recently (typing guard). (read)
- If `INT` is still low after the read, stock does one extra 1-byte read of `reg 0x00` (4 s timeout), which releases `INT` through its STOP. (read)
- Stock addresses pads without waiting for `INT` only for configuration: at every boot (`reg 0x07 = 0`, `reg 0x08`, `reg 0x01`, a 17-byte probe of `reg 0x00`, then `reg 0x00`), on USB suspend (`reg 0x07 = 4`) and resume (`5`), before MCU sleep (`4`), on some key and host commands, and `7` before its "mode 2" reboot. All with timeouts of 1.5-6 s. (read)
- `Touch Port:%d Error` is printed only when the boot probe fails (160 ms timeout); stock then clears the pad's present bit and skips starting its consumer thread ([stock-firmware.md](stock-firmware.md#when-stock-talks-to-a-pad)). There is no retry, no bus recovery, no GPIO action, and no pad reset or power control anywhere in stock. (read)

## Scan, gesture and timing

Observed from `PB0..PB3` `INT` falling edges ([clockwise.yml](../captures/touchpads/clockwise.yml), [clockwise.csv](../captures/touchpads/clockwise.csv)) and idle poll windows ([sr-0b.yml](../captures/touchpads/sr-0b.yml)), interpreted against the pad code.

**Main loop** (`0x35e4`, read): five phases. Phase 0 runs the power-state logic (and deep-sleeps in states 2-4), phase 1 starts a scan of all electrodes (one CSD interrupt per electrode), phase 2 sleeps in plain `wfi` until the scan is done, phase 3 computes baselines, thresholds, centroid, regs `0x11..0x16` and the gesture machine, phase 4 applies register writes. Every wake in a sleep state runs one full scan with the same settings as active; there is no reduced sleep scan. State 4 skips scanning; state 0 does not scan. (read; vendor AN85951 7.1 confirms CapSense cannot run in deep sleep)

**Time base.** A 10 ms tick from TCPWM counter 0 (period 10000, `0x3070` handler). The 10 ms is inferred from the register setup plus the measured ~1 s active-to-light delay against the 100-tick threshold. Ticks advance only while the CPU is awake. (likely)

**Scan pass time while active** (likely; inferred from `INT` low widths and retrigger periods): S-R and S-L about 8.6 ms (about 115 Hz), F-L about 4.6 ms (about 215 Hz), F-R about 15.7 ms (about 64 Hz). The pass time depends on the scan resolution the auto-tuner picked from `reg 0x08` and the measured sensor capacitance; the per-pad resolution itself is not observable over I2C. (open)

**Touch detection** (read): an electrode is on when its difference count exceeds the finger threshold plus hysteresis (minus hysteresis once on); the widget turns on after **3 consecutive scans** with an electrode on and off on the first scan with none; differences at or below the noise threshold are zeroed; the baseline follows a 1/256 IIR only while the signal is small. Position is a 3-electrode centroid around the strongest electrode, raw `0..4096`, filtered by a median of 3, an IIR, an adaptive IIR and a 2-sample average.

| State (`reg 0x07`) | Entry | Observed NACK-to-NACK period | Firmware wake period (nominal) | Scans | Confidence |
| --- | --- | --- | --- | --- | --- |
| **Active (`0x01`)** | any debounced touch | n/a | none (back to back) | every 4.6-15.7 ms by pad | read; pass time likely |
| **Light sleep (`0x02`)** | ~1.0 s after the last touch (100 ticks) | 111-112 ms | 120 ms | one per wake | observed; read |
| **Deep sleep (`0x03`)** | `reg9 x 8` state-2 wakes (~54 s) | 178-179 ms | 192 ms | one per wake | observed; read |
| **Suspend (`0x04`)** | host write only | not observed | 500 ms | none | read |

- Pads stay awake ~1.0 s after finger lift (959-1016 ms measured). (observed)
- The observed periods are 0.93× nominal: the firmware assumes a 40 kHz ILO (`ms × 40000 / 1000` at `0x3b2e`), and the real ILO runs at about 43 kHz on this pad. The ILO is specified at 20-80 kHz, ±60% uncalibrated (datasheet SID237; Architecture TRM 8.2.2). The pad's ILO-compensation routine (`0x293c`) evidently does not take effect, probably because its measurement cannot complete across deep sleep. (vendor; read; likely)
- **Shortest touch that produces `INT`** (estimate from the code, not measured): active, about 3 scans + 20-30 ms (about 50-75 ms on S-R); light sleep, 3 scans spread over 2-3 wakes plus 30 ms, roughly 0.25-0.4 s; deep sleep roughly 0.4-0.6 s. This is why quick taps on a sleeping pad give no `INT` while slow swipes do. (likely)
- The `INT` pulse rates in the table below are the clear-and-retrigger loop of an unread pad (see [Bus topology and pad mapping](#bus-topology-and-pad-mapping)), **not** scan rates and not gesture events. The period is the 3-tick re-detection gate (20-30 ms) rounded up to whole scan passes: 3 or 4 passes on `PB0`/`PB2`, 2 on `PB1`, 6-7 on `PB3`. (read)

  | Pad | `clockwise.yml` | `clockwise.csv` in-burst mean |
  | --- | --- | --- |
  | `PB0` | 34.7 Hz | 34.3 Hz |
  | `PB1` | 31.9 Hz | 30.8 Hz |
  | `PB2` | 34.4 Hz | 34.8 Hz |
  | `PB3` | 24.7 Hz mean (31 is the median) | 34.5 Hz |

  All observed.
- Writing `reg 0x07 = 1` keeps a pad awake only for about 1 s; a value of `7` or more keeps it scanning until the next touch, at higher power. (read; untested)

## Probing commands (`hhkb-studio-re-prober` & `toolkit`)

See [firmware.md](firmware.md#prober-at-commands) for the full AT command table. Key pad-probing helpers:

- `nu toolkit/mod.nu --elevate <sudo|doas|run0|pkexec> fw access` (`--remove` to revoke) installs temporary `/run/udev/rules.d/70-hhkb-studio-re-tmp.rules` until next reboot.
- `AT+WATCH=<p1>[,<p2>...]` floating-input GPIO edge watcher (`+EDGE: ms= pin= val=`).
- `AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>` 1-byte register select + repeated-START read (never writes register data).
- `AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]` diff-streaming `WRRD` watcher that rides through sleep timeouts/NACKs. Each attempt waits out up to 1 s of clock stretching, so a sleeping pad slows the watch rather than being cut off; see driver rule 8. (read)
- `nu toolkit/mod.nu fw probe --autolease --timeout 15sec regwatch PB9 PB8 0b 11 0d 20 | save -f captures/touchpads/sr-0b-live.yml` acquires and releases `AT+I2CLEASE` automatically and returns structured Nushell tables.

## RMK and custom CY8C4014 roadmap

Unimplemented items below are tagged `(plan)` and unmeasured targets `(estimate)`; implemented Phase 1 behavior is tagged `(observed)`.

- **RMK, phase 1: stock pads to USB MIDI (`hhkb-studio-re-rmk`).**
  - Uses async hardware `I2C1` (IRQ/DMA) on `PB9`/`PB8`. (observed)
  - **Wake-then-poll.** `EXTI` on `PB0..PB3` wakes the STM32. While any pad is touched, the STM32 polls the live block (`0x11..0x1D`) at a fixed rate, and returns to waiting on `INT` after release plus a short grace period. Under such polling a still finger raises one `INT` at touchdown (each poll's STOP releases it), so polling, not `INT`, carries a held touch. Polling also suppresses `0x05`/`0x06` events; the driver uses the live centroid, which is unaffected. (observed; behavior read)
  - **Implemented** (`crates/hhkb-studio-re-rmk/src/touchpad.rs`; frame parser and state machine in `crates/hhkb-studio-re-proto/src/touchpad.rs`, host-tested). On 2026-12-01 the INT-gated version with 50 ms bus timeouts and a 60 ms per-operation bound completed 4,974 reads with no error. (observed) Since then the bounds were raised to 650 ms and 700 ms (matching `DETACH_TIMEOUT = 900 ms` in [i2c-lease.md](i2c-lease.md#handoff-in-the-composite-image)), so a read that meets a sleeping pad after an `EXTI` glitch is waited out per Driver Rule 2; that build has not run on hardware. The driver does not perform the recovery of Driver Rule 3 after a failed read. (open) Constants (estimate, to be tuned):
    - `POLL_PERIOD_MS = 10`. An active S-R pad rescans every ~8.6 ms, so 10 ms polling sees nearly every pass. (estimate)
    - `RELEASE_GRACE_MS = 200`: a pad leaves polling after reporting not-touched for this long. That is well inside the ~1 s awake window after lift, so grace polls never meet a sleeping pad. (read: the pad stays in state 1 for 100 ticks after the last touch)
    - `LOST_AFTER_FAILS = 5`: consecutive failed or invalid reads (~50 ms when the pad answers; up to 3.5 s if every read times out) before a pad counts as lost and its note is forced off.
  - Only pads that raised `INT`, or still report touched within the grace, are polled. After a bus (re-)attach, only pads whose `INT` is low at that moment are read; a pad held still through a lease is picked up at its next `INT`. (read from code)
  - Every polled frame is validated against misalignment and truncation (see above). The parser rejects a frame whose first byte is `0x11` (misaligned), whose reserved byte `0x19` is not `0x00` (truncated, `0xFF` tail), that sets bits `3..7` of `0x11` or has an event ID or direction outside the known values, whose mask sets bits above 12 or whose centroid lies outside `0..64`, or whose electrode count differs from the mask's popcount or from the touch bit. Every frame of `sr-0b-live.yml` passes except the 12 misaligned ones. (observed) Event `0x0B` can be dropped from the accepted set: the pad cannot emit it. (read)
  - Wired MIDI goes out through `embassy_usb::class::midi::MidiClass` on `transport.usb_builder()`: one note per pad as a touch gate, one controller for position. (observed) "~6-10 KiB flash, < 2 KiB RAM", "0 µA on battery when USB is disconnected", and compatibility with low-power MSI clocks are `(estimate)`.
- **Phase 3, custom CY8C4014 firmware (optional / future).** See [cy8c4014-custom-fw.md](cy8c4014-custom-fw.md). The pad prepares data, the STM32 does the I2C read and MIDI/USB framing, and modes switch over I2C. Preserving `*(uint8_t *)0x127F` (I2C address) and the bootloader-entry write (`0x20000064 = 0x40` + `CySoftwareReset()`) is expected to keep compatibility with the stock PSoC 4 bootloader (protocol established in [pad-flasher.md](pad-flasher.md), hardware reflash still open). A custom image should also stop the SCB clock around deep sleep (SCB datasheet pp.56, 86), enable the I2C wake interrupt, check for bus activity before sleeping, and never ship a no-wake state like stock's state 6. (plan) Footprint (~3-4 KiB flash, ~650 B SRAM) and scan rates (~35 Hz `GESTURE`, ~80-100 Hz `MIDI_*`, ~100-250 Hz `RAW_DIFFS`) are targets to be measured; stock already scans at 64-215 Hz while active. (estimate)

## Open questions / to be measured

Hardware tests are defined in [counter-test-protocol.md](counter-test-protocol.md).

- Which mechanism jammed `SCL` on 2026-12-01 (CT-P1, CT-P8). (open)
- Whether an unread still finger really produces the 20-30 ms retrigger train and a read one produces a single `INT` (CT-P2). (open)
- Stretch length on a sleeping pad with a patient master, and whether the pad ever NACKs an address (CT-P4). (open)
- Scan resolution and thresholds per pad, and the exact scan pass times. (open)
- What `reg 0x08 = 0x00` or `0xFF` does to touch detection, and how long a retune blocks the pad. (open)
- A read on hardware of `0x0a`, which would confirm the `tp3` mapping (`0x09` reads `0x22`, see above). (open)
- Why Front Left reads `0x00..0x04` as zero. (open)
- Bootloader behavior after `reg 0x04 = 0xAA`: entry and the first identity reply are observed, the rest is open; see [pad-flasher.md](pad-flasher.md#7-observed-on-hardware-2026-12-01).
