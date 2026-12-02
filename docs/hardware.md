# Hardware reference

Hardware facts confirmed on a production HHKB Studio US unit, PD-ID100 rev A2, unless tagged otherwise (see [confidence tags](../README.md#confidence-tags)).

## PCBs

Three boards sit inside the case:

| Board | Silkscreen | Parts |
| --- | --- | --- |
| Controller | `27-050-0767-105S V1.5 PFU Mocha KB USB Board` | STM32L433RCT6, 6-position DIP switch block (`SW2`), USB-C port, Front Left / Front Right / Side Left / Side Right (`F-L`/`F-R`/`S-L`/`S-R`) FFC connectors |
| Key matrix | `27-050-0768-103S V1.3 PFU Mocha KB US` | Hot-swap switch sockets, matrix diodes, FFC connector |
| Space-bar row | `27-050-0770-104S` | Space-bar row switches and SW1 |

Trace maps for the controller and key matrix boards live in [media-index.md](media-index.md).

## Main microcontroller

The board uses an STM32L433RCT6 in an LQFP64 package: ARM Cortex-M4, 256 KiB flash, 64 KiB SRAM. Readout protection is set to RDP level 1, `OPTR` low byte `0xBB`, so SWD and ST's ROM DFU cannot read or program flash.

`BOOT0` on `PH3` is pulled low during normal operation and pulled high by SW1 when pressed. `PC14` and `PC15` are wired as key matrix columns, which rules out a 32 kHz LSE crystal.

## Flash memory map

| Range | Size | Contents |
| --- | --- | --- |
| `0x08000000..0x08005FFF` | 24 KiB | PFU HID bootloader code (`0x08006000..0x08007FFF` is blank) |
| `0x08008000..0x080083FF` | 1 KiB | 16-byte app record at `0x08008000` rewritten by PFU's bootloader on every flash (`0x08008010..0x080083FF` blank); see [flash-path.md](flash-path.md#app-record-at-0x08008000) |
| `0x08008400..0x0802F000` | 155 KiB | Application image; stock B0.09 is 92,750 B with reset vector `0x080086C1` |
| `0x0802F000..` | Reserved | Internal flash region referenced by stock code (`0x0802F000`, `0x0802F108`), blank on this unit; stock also accesses an external I2C EEPROM at `0x54` (which one stores user settings is `(open)`) |

## USB identities

| Mode | VID:PID | Interface |
| --- | --- | --- |
| Stock application | `04fe:0016` | Five interfaces including VIA vendor HID on usage page `0xFF60`, 32-byte reports, no Report ID |
| PFU HID bootloader | `04fe:0015` | Single vendor HID interface on usage page `0xFF00`, descriptor `06 00 ff`, 64-byte reports, no Report ID |
| ST ROM DFU | `0483:df11` | Standard ST system-memory DFU, "STM32 BOOTLOADER" |
| Custom prober and RMK | `1209:0001` | pid.codes test ID used by `crates/hhkb-studio-re-prober/` and `crates/hhkb-studio-re-rmk/` so PFU's tools ignore them |

## Key matrix

Pin assignments come from the stock B0.09 disassembly in [stock-firmware.md](stock-firmware.md).

Rows 0 to 7 map to `PB15`, `PB14`, `PB13`, `PB12`, `PB11`, `PB10`, `PA15`, and `PE15`. `PE15` is not bonded out on the LQFP64 package; QMK uses row 7 as a virtual row for gesture-pad keycodes. Columns 0 to 14 are all on port C: `PC15`, `PC14`, `PC2`, `PC12`, `PC11`, `PC10`, `PC9`, `PC8`, `PC7`, `PC6`, `PC0`, `PC4`, `PC3`, `PC1`, `PC13`.

Stock QMK scans `COL2ROW`, current flowing from column through diode to row. It switches one row at a time to open-drain low and reads the columns under internal pull-ups, with `0` meaning pressed.

## SWD debug pads

`PA13` (pin 46, `SWDIO`) and `PA14` (pin 49, `SWCLK`) route to backside test pads `T15` and `T16` on the controller board, traced from the crops in [media/swd-traces/](../media/swd-traces/) and not yet probed electrically. `NRST` is reachable at SW1. Stock firmware reconfigures both pins as GPIO outputs early in board init (`PA13` driven low, `PA14` high), so SWD is only usable before that point or under custom images while `PA14` is idle (`AT+LEDTEST` drives `PA14` as the LED rail gate and restores it to `AF0` pull-down on exit; see [led-protocol.md](led-protocol.md)).

## SW1 reset and ROM DFU switch

SW1 is a small tactile switch on the key PCB, right beside the Space socket under the space bar. Pressing it while `hhkb-studio-re-prober` was running gave clear timings:

| Press duration | Result |
| --- | --- |
| Tap under 1 s | Plain hardware reset into the installed app; `RCC_CSR` reads `0x04000602`, `PINRSTF` alone |
| 2 s hold | Plain hardware reset |
| 5 s hold | Enters ST ROM DFU on `0483:df11`, enumerating about 4 s after press |

SW1 drives `NRST` and holds `BOOT0` (`PH3`) high while pressed. Going by 1-second USB timestamps, the reset pulse releases on its own around the 3-second mark. If your finger is still on the switch then, the chip samples `BOOT0` high and boots ST's ROM DFU. The RC or supervisor circuit behind SW1 is not traced yet.

A quick tap on SW1 is the only reset button. Battery-powered behavior when unplugging USB has not been observed (no batteries were fitted during testing). (open) Because ST's ROM DFU cannot be erased, bad application code that does not modify option bytes cannot brick the board. Under RDP 1, ROM DFU cannot read or write flash, so its only way out is an RDP regression that mass-erases the chip and PFU's bootloader with it. See [flash-path.md](flash-path.md).

## Secondary subsystems

- **Gesture pads.** Four Cypress CY8C4014LQI-422 (PSoC 4000, Cortex-M0, Silicon ID `0x0A48119A`) strips sit in the case rim: `Side Left` (`PB2`, `0x08`), `Front Left` (`PB3`, `0x09`), `Front Right` (`PB1`, `0x0a`), and `Side Right` (`PB0`, `0x0b`). They share `I2C1` on `PB9` (`SDA`) / `PB8` (`SCL`) and pull `PB0..PB3` low when they publish a gesture event; the line is released by the next I2C transaction to that pad or after about one scan pass. A pad that is never read re-publishes touchdown every 20-30 ms while a finger rests on it. Pads `0x0b` (ID `0x42`), `0x08` (ID `0x12`), and `0x09` (ID `0x22`) have been read on hardware (`0x0a` is not yet read). (observed) A sleeping pad holds `SCL` low on its address until its next wake (up to about 112, 179, or 470 ms by sleep state), and on 2026-12-01 one pad held `SCL` low until power was removed after a driver abandoned transfers after 5 ms. See [touchpad-protocol.md](touchpad-protocol.md) for the register map, timing, jam analysis, driver rules, and `.cyacd` flash layout.
- **Pad connectors.** Each pad FFC has eight contacts: 1, 3, 4, and 7 carry signals and 2, 5, 6, and 8 are ground, read by eye from the controller board on 2026-12-01 and consistent with the raw photo of F-R (`J9`). Four signal contacts fit supply, `SDA`, `SCL`, and `INT`, which leaves no room for a reset or enable line. (likely) On `J9` the raw photo shows a part footprint beside each signal contact: `C130` and `R102` on contact 1 are fitted; `C131`, `C132`, and `C133` on contacts 3, 4, and 7 are empty. Contacts 3 and 4 leave as a parallel pair to neighboring vias. Tentatively: contact 1 = supply (the only decoupled line), 3 and 4 = the I2C pair, 7 = `INT`; none of this is meter-checked, and the order within the I2C pair is unknown. (open)
- **Pad reset and power.** The STM32 cannot reset or power-cycle a pad. (likely) Stock firmware has no pad reset line, no power switching, and no bus recovery; its only pad-reset-like actions are I2C register writes. The pad's own XRES pin (pin 24, internal pull-up, datasheet 001-89638) has no connector contact by the count above. The one unexplained output, `PA13`, is driven low by stock and left high by the custom images, and the pads work under both, so it does not switch the pad supply. Writing `0xAA` to pad register `0x04` resets a pad into its bootloader, but only over a working bus. Removing power (USB unplug for about 5 s with no batteries) is the only way to clear a pad that holds `SCL`. Whether the pad supply itself comes from an always-on rail is not meter-checked. (open)
- **I2C EEPROM.** Stock firmware writes an EEPROM at 7-bit `0x54` on the same `I2C1` bus, with `PB7` as write-protect. (read; not seen on hardware)
- **Pointing stick.** Stock QMK drives it as a standard PS/2 mouse via `ps2_mouse_init`, with clock on `PB5` (falling-edge interrupt) and data on `PB4`, and switches its power with `PA1` (open-drain, active low). These assignments are read from the stock code and are not confirmed on hardware. (likely)
- **Other stock pins.** `PC5` is USB VBUS detect and a standby wake pin; `PD2` enables the battery-voltage divider read on `PA0`; `PB6` is an open-drain control line to the Bluetooth module. Read from the stock code, roles inferred; see [stock-firmware.md](stock-firmware.md#pin-roles-found-in-the-board-code). (likely)
- **Bluetooth.** A Nordic nRF52 runs its own firmware at `0x00019000` over a SoftDevice. Exact chip variant and board position are unconfirmed. Stock firmware talks to it over `USART2` (`PA2`/`PA3`, 115200 8N1); see [bt-protocol.md](bt-protocol.md).
- **LEDs.** Four status RGB LEDs on `PA4..PA7` (select) × `PA8..PA10` (color), gated by `PA14`; see [led-protocol.md](led-protocol.md).
- **DIP switches.** The block (`SW2`) has six positions, not five, although stock debug strings name DIP switches 1 to 5. In the raw board photo of 2026-11-30 only switch 5 is on. With no key switches fitted, matrix position (row 6, column 4) reads closed, which fits one DIP switch being on; the switch-to-position map is untested and their GPIO routing unconfirmed. (likely)
