# Stock firmware analysis (PFU B0.09)

Static Thumb disassembly of PFU's B0.09 STM32 application, the 92,750-byte `MAIN` section from `PD-ID100_B009_US.bin`. It links at `0x08008400`, so `file_offset = address - 0x08008400`.

Confidence tags below use four levels: `confirmed` means tested on the hardware unit, `read` means plain in the disassembly or static tables, `likely` means inferred from surrounding code or strings, and `open` means unresolved from static analysis alone.

## Image layout

- **Vector table.** Sits at offset 0 (`0x08008400`) with no header ahead of it. Initial SP is `0x20000800` and the reset vector is `0x080086C1`. (read; base address confirmed)
- **Build strings.** `HHKB-Studio`, QMK `0.16.9-99-gc03e18-dirty`, `2025-12-05-11:43:59`. (read)
- **22-byte trailer.** The image ends in a standard 16-byte DFU suffix (`ff ff 11 df 83 04 00 01 "UFD" 10` plus CRC-32 `7fbba6a7`, which verifies), followed by version `02 24` (`0x0224`), then four bytes `13 c7 de 35`. (read)
- **Final four bytes (`13 c7 de 35`).** Still unidentified. I tested CRC-32 (`0x04C11DB7`, `0x1EDC6F41`, and `0x741B8CD7` across all reflection, init, and XOR variants), Adler-32, and 8/16/32-bit sums and XORs over the payload with and without the suffix and version. None matched. Zeroing those four bytes on hardware still boots, so they do not gate startup. (confirmed non-gating; algorithm open)
- **Settings flash region.** `0x0802F000` and `0x0802F108` are the only flash literals outside the app image referenced by code. Settings storage starts at `0x0802F000`, and `hhkb-studio-re-prober` confirmed that region is blank on this unit. (likely)

## Bootloader handover

The VIA handler loads `data[1]` from command `0B <mode>` and calls `0x0801509C` from `0x08015212`:

```text
[0x2000FFF8] = 0xAEDEAEDE
mode 1:  [0x2000FFFC] = 0xDEADBEEF
mode 2:  [0x2000FFFC] = 0x0D15EA5E
         0x0800B78C(0xABFF, 250)     ; likely sets colour on four LEDs and waits 250 ms
         0x0800DF24(7)               ; sends command 7 to each of four devices (the pads)
SCB->AIRCR = 0x05FA0004 | (AIRCR & 0x700)   ; SYSRESETREQ
```

(read)

- **Mode 1 (`0B 01`, ST ROM DFU).** The app itself handles this. Early in startup at `0x08017EC8`, it checks `[0x2000FFFC] == 0xDEADBEEF`, overwrites it with `0x0E0351AE`, loads SP and PC from `0x1FFF0000`, and jumps into ST's ROM. You reach ROM DFU through the app, not through PFU's bootloader. (read)
- **Mode 2 (`0B 02`, PFU HID bootloader).** The app never checks for `0x0D15EA5E`, so PFU's bootloader reads it after reset. Writing both words (`0x2000FFF8 = 0xAEDEAEDE`, `0x2000FFFC = 0x0D15EA5E`) and resetting from `hhkb-studio-re-prober` lands in PFU's bootloader every time. A second stock routine at `0x08017E98` writes only `0x2000FFFC` before resetting, so `0x2000FFF8` may be optional. (handover confirmed; `0x2000FFF8` necessity open)
- **Startup key combo.** Code at `0x08012820` branches to `0x08017E98` on boot when a matrix key reads pressed and bit 5 of a GPIO input register is high. That looks like an application-level hardware combo for entering firmup mode. (likely; exact pin and key untraced)

## Key matrix

Two tables of ChibiOS line values (`GPIOx_base | pin`) drive matrix init at `0x08014490` and row scanning at `0x080144CC`. (read)

| Axis | Table address | Pins in index order |
| --- | --- | --- |
| Rows 0..7 | `0x0801E078` | `PB15 PB14 PB13 PB12 PB11 PB10 PA15 PE15` |
| Columns 0..14 | `0x0801E03C` | `PC15 PC14 PC2 PC12 PC11 PC10 PC9 PC8 PC7 PC6 PC0 PC4 PC3 PC1 PC13` |

To scan a row, the firmware switches the row pin to mode `5` (open-drain output) and pulls it low, reads columns from `IDR` (`0` = pressed), then restores the row to mode `0x20` (input with pull-up). Diodes point `COL2ROW`, column through diode to row. (read)

`PE15` is not bonded out on LQFP64, so row 7 is a virtual row for gesture-pad events. (read; purpose likely) `PC14` and `PC15` are matrix columns, which leaves no pins for a 32 kHz LSE crystal. (read)

## Stock keymap

Four layers of 8 x 15 16-bit QMK keycodes begin at `0x0801DB70` (file offset `0x15770`), 240 bytes each. (read)

Layer 0 by `(row, column)`:

```text
      0      1  2  3  4  5      6  7  8     9     10 11  12  13     14
0     Esc    1  2  3  4  5      6  7  8     9     0  -   =   \      `
1     Tab    Q  W  E  R  T      Y  U  I     O     P  [   ]   Del    Bspc
2     LCtrl  A  S  D  F  G      H  J  K     L     ;  '   .   .      Enter
3     LShift Z  X  C  V  B      N  M  ,     .     /  .   .   RShift MO(1)
4     .      .  LAlt LGui . Space . . RGui  RAlt  .  .   .   .      .
5     .      .  .  .  F4h 5102h F6h . .     .     .  Up  Down .     .
6     .      .  .  .  .  .      .  .  .     .     .  Left Right .   .
7     .      .  .  5F8Ch 5F8Dh . . .  .     .     .  F9h FAh .      .
```

- **Mouse buttons.** `(5,4)` through `(5,6)` hold `0x00F4` (mouse button 1), `0x5102` (`MO(2)`), and `0x00F6` (mouse button 3). (read; left/middle/right assignment likely)
- **Virtual gesture keys.** `Up`/`Down`, `Left`/`Right`, `0x00F9`/`0x00FA` (mouse wheel), and `0x5F8C`/`0x5F8D` in rows 5 to 7 repeat unchanged on every layer and match the four gesture pads' default actions. (likely)
- **Other layers.** Layer 1 is the HHKB Fn layer. Layer 2 holds PFU custom keycodes `0x5F9E..0x5FA7` for Bluetooth and profiles. Layer 3 is transparent. (read)
- **Backspace and Delete.** Both `(1,13)` (`Del`) and `(1,14)` (`Bspc`) exist in the matrix table, though the US board only has one physical switch there. (open: which index holds the US switch)

## Other peripheral references

- **Peripheral bases.** Code touches `USB`, `I2C1` (`0x40005400`), `USART2` (`0x40004400`), `IWDG`, `RTC`, `TIM1`, `TIM15`, and `EXTI`. `I2C1` fits the gesture pads and `USART2` fits the nRF52 link. (likely)
- **Touchpad pin table (`0x0801E0A8`).** Lists `PB2`, `PB3`, `PB1`, `PB0` followed by `10 12 14 16`, right next to `Touch Port:%d Error`. `PB0..PB3` had external pull-ups in a live pin survey, so this looks like one control or I2C line per pad plus their addresses. (likely)
- **Unidentified pin table (`0x0801E278`).** Lists `PA4`, `PA5`, `PA6`, `PA7`. Role unknown. (open)
- **Pointing stick.** Uses QMK's `ps2_mouse` driver (`ps2_mouse_init: sending reset`, `read BAT`, `read DevID`). (read)
- **Board strings.** Debug output names the pads `Side Left`, `Front Left`, `Front Right`, `Side Right`, and mentions DIP switches 1 to 5. (read)
