# Hardware reference

Hardware facts confirmed on a production HHKB Studio US unit, PD-ID100 rev A2, unless marked inferred or unconfirmed.

## PCBs

Three boards sit inside the case:

| Board | Silkscreen | Parts |
| --- | --- | --- |
| Controller | `27-050-0767-105S V1.5 PFU Mocha KB USB Board` | STM32L433RCT6, DIP switches 1 to 5, USB-C port, F-L/F-R/S-L/S-R FFC connectors |
| Key matrix | `27-050-0768-103S V1.3 PFU Mocha KB US` | Hot-swap switch sockets, matrix diodes, FFC connector |
| Space-bar row | `27-050-0770-104S` | Space-bar row switches and SW1 |

Trace maps for the controller and key matrix boards live in [media-index.md](media-index.md).

## Main microcontroller

The board uses an STM32L433RCT6 in an LQFP64 package: ARM Cortex-M4, 256 KiB flash, 64 KiB SRAM. Readout protection is set to RDP level 1, `OPTR` low byte `0xBB`, so SWD and ST's ROM DFU cannot read or program flash.

`BOOT0` on `PH3` is pulled low during normal operation and pulled high by SW1 when pressed. `PC14` and `PC15` are wired as key matrix columns, which rules out a 32 kHz LSE crystal.

## Flash memory map

| Range | Size | Contents |
| --- | --- | --- |
| `0x08000000..0x08008400` | 33 KiB, 33,792 B | PFU HID bootloader, CRC-32 `181df4b9` |
| `0x08008400..0x0802F000` | 155 KiB | Application image; stock B0.09 is 92,750 B with reset vector `0x080086C1` |
| `0x0802F000..` | Reserved | Settings storage; stock code references `0x0802F000` and `0x0802F108`, blank on this unit |

## USB identities

| Mode | VID:PID | Interface |
| --- | --- | --- |
| Stock application | `04fe:0016` | Five interfaces including VIA vendor HID on usage page `0xFF60`, 32-byte reports, no Report ID |
| PFU HID bootloader | `04fe:0015` | Single vendor HID interface on usage page `0xFF00`, descriptor `06 00 ff`, 64-byte reports, no Report ID |
| ST ROM DFU | `0483:df11` | Standard ST system-memory DFU, "STM32 BOOTLOADER" |
| Custom prober and RMK | `1209:0001` | pid.codes test ID used by `crates/hhkb-studio-re-prober/` and `crates/hhkb-studio-re-rmk/` so PFU's tools ignore them |

## Key matrix

Pin assignments come from the stock B0.09 disassembly in [stock-firmware.md](stock-firmware.md).

Rows 0 to 7 map to `PB15`, `PB14`, `PB13`, `PB12`, `PB11`, `PB10`, `PA15`, and `PE15`. `PE15` is not even bonded out on the LQFP64 package; QMK uses row 7 as a virtual row for gesture-pad keycodes. Columns 0 to 14 are all on port C: `PC15`, `PC14`, `PC2`, `PC12`, `PC11`, `PC10`, `PC9`, `PC8`, `PC7`, `PC6`, `PC0`, `PC4`, `PC3`, `PC1`, `PC13`.

Stock QMK scans `COL2ROW`, current flowing from column through diode to row. It switches one row at a time to open-drain low and reads the columns under internal pull-ups, with `0` meaning pressed.

## SWD debug pads

`PA13` (pin 46, `SWDIO`) and `PA14` (pin 49, `SWCLK`) route to backside test pads `T15` and `T16` on the controller board. I traced both nets from the crops in [media/swd-traces/](../media/swd-traces/) and have not probed them electrically yet. `NRST` is reachable at SW1.

## SW1 reset and ROM DFU switch

SW1 is a small tactile switch on the key PCB, right beside the Space socket under the space bar. Pressing it while `hhkb-studio-re-prober` was running gave clear timings:

| Press duration | Result |
| --- | --- |
| Tap under 1 s | Plain hardware reset into the installed app; `RCC_CSR` reads `0x04000602`, `PINRSTF` alone |
| 2 s hold | Plain hardware reset |
| 5 s hold | Enters ST ROM DFU on `0483:df11`, enumerating about 4 s after press |

SW1 drives `NRST` and holds `BOOT0` (`PH3`) high while pressed. Going by 1-second USB timestamps, the reset pulse releases on its own around the 3-second mark. If your finger is still on the switch then, the chip samples `BOOT0` high and boots ST's ROM DFU. The RC or supervisor circuit behind SW1 is not traced yet.

Unplugging USB with batteries in the case does not power-cycle the MCU, so a quick tap on SW1 is the only real reset button. Because ST's ROM DFU cannot be erased, bad application code cannot brick the board. Under RDP 1, ROM DFU cannot read or write flash, so its only way out is an RDP regression that mass-erases the chip and PFU's bootloader with it. See [flash-path.md](flash-path.md).

## Secondary subsystems

- **Gesture pads.** Four Cypress CY8C4014 (PSoC 4000, Cortex-M0) strips sit in the case rim: `Front Left`, `Side Left`, `Front Right`, and `Side Right`. They speak I2C only and take `.cyacd` firmware images. `PB0..PB3` showed external pull-ups in a live pin survey, and stock firmware lists `PB2, PB3, PB1, PB0` next to `10 12 14 16` near the string `Touch Port:%d Error`. Exact SDA, SCL, and control wiring is still unconfirmed.
- **Pointing stick.** Stock QMK drives it as a standard PS/2 mouse via `ps2_mouse_init`. Pin assignments are not confirmed on hardware.
- **Bluetooth.** A Nordic nRF52 runs its own firmware at `0x00019000` over a SoftDevice. Exact chip variant and board position are unconfirmed. Stock firmware references `USART2` at `0x40004400`, which is the likely host link.
- **DIP switches and LEDs.** Stock debug strings name DIP switches 1 to 5 and four LEDs, but their GPIO pins are unconfirmed.
