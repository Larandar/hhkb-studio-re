# Stock firmware analysis (PFU B0.09)

Static Thumb disassembly of PFU's B0.09 STM32 application, the 92,750-byte `MAIN` section from `PD-ID100_B009_US.bin`. It links at `0x08008400`, so `file_offset = address - 0x08008400`.

Confidence tags follow [README.md](../README.md#confidence-tags) (`(observed)`, `(read)`, `(likely)`, `(open)`).

## Image layout

- **Vector table.** Sits at offset 0 (`0x08008400`) with no header ahead of it. Initial SP is `0x20000800` and the reset vector is `0x080086C1`. (read; base address observed)
- **Build strings.** `HHKB-Studio`, QMK `0.16.9-99-gc03e18-dirty`, `2025-12-05-11:43:59`. (read)
- **22-byte trailer.** The image ends in a standard 16-byte DFU suffix (`ff ff 11 df 83 04 00 01 "UFD" 10` plus CRC-32 `7fbba6a7`, which verifies), followed by version `02 24` (`0x0224`), then four bytes `13 c7 de 35`. (read)
- **Final four bytes (`13 c7 de 35`).** Still unidentified. Tested CRC-32 (`0x04C11DB7`, `0x1EDC6F41`, and `0x741B8CD7` across all reflection, init, and XOR variants), Adler-32, and 8/16/32-bit sums and XORs over the payload with and without the suffix and version; none matched. Zeroing those four bytes on hardware still boots, so they do not gate startup. (observed non-gating; algorithm open)
- **Settings flash region.** `0x0802F000` and `0x0802F108` are the only flash literals outside the app image referenced by code. Settings storage starts at `0x0802F000`, and `hhkb-studio-re-prober` confirmed that region is blank on this unit. (likely)

## Bootloader handover

The VIA handler loads `data[1]` from command `0B <mode>` and calls `0x0801509C` from `0x08015212`:

```text
[0x2000FFF8] = 0xAEDEAEDE
mode 1:  [0x2000FFFC] = 0xDEADBEEF
mode 2:  [0x2000FFFC] = 0x0D15EA5E
         0x0800B78C(0xABFF, 250)     ; likely sets color on four LEDs and waits 250 ms
         0x0800DF24(7)               ; writes pad register 0x07 = 7 to all four pads (6 s timeout each)
SCB->AIRCR = 0x05FA0004 | (AIRCR & 0x700)   ; SYSRESETREQ
```

(read)

- **Mode 1 (`0B 01`, ST ROM DFU).** The app itself handles this. Early in startup at `0x08017EC8`, it checks `[0x2000FFFC] == 0xDEADBEEF`, overwrites it with `0x0E0351AE`, loads SP and PC from `0x1FFF0000`, and jumps into ST's ROM. You reach ROM DFU through the app, not through PFU's bootloader. (read)
- **Mode 2 (`0B 02`, PFU HID bootloader).** The app never checks for `0x0D15EA5E`, so PFU's bootloader reads it after reset. Writing both words (`0x2000FFF8 = 0xAEDEAEDE`, `0x2000FFFC = 0x0D15EA5E`) and resetting from `hhkb-studio-re-prober` lands in PFU's bootloader every time. A second stock routine at `0x08017E98` writes only `0x2000FFFC` before resetting, so `0x2000FFF8` may be optional. (handover observed; `0x2000FFF8` necessity open)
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
- **Touchpad pin table (`0x0801E0A8`).** Lists `PB2`, `PB3`, `PB1`, `PB0` followed by `10 12 14 16`, right next to `Touch Port:%d Error`. These are the four pads' `INT` lines (falling-edge `EXTI`) and their 8-bit I2C addresses. (read)
- **LED select pin table (`0x0801E278`).** Lists `PA4`, `PA5`, `PA6`, `PA7` in left-to-right slot order for the four status RGB LEDs; see [led-protocol.md](led-protocol.md). (read; placement observed)
- **Pointing stick.** Uses QMK's `ps2_mouse` driver (`ps2_mouse_init: sending reset`, `read BAT`, `read DevID`). (read)
- **Board strings.** Debug output names the pads `Side Left`, `Front Left`, `Front Right`, `Side Right`, and mentions DIP switches 1 to 5. (read)
- **Watchdog.** Only the ChibiOS WDG object init at `0x0801C500` was found; whether a watchdog is ever started was not searched. (open)

## Pin roles found in the board code

From the board init at `0x0800D8A8`, the board GPIO default table at `0x0801E760` (applied by `0x0801C514`), and the routines named below. Pin levels are (read); roles come from context and strings and are (likely) unless stated.

| Pin | Stock use | Evidence | Confidence |
| --- | --- | --- | --- |
| `PA1` | Pointing-stick power enable, open-drain, active low. Released (high) at boot, driven low by `0x0800BD54(1)` before `ps2_mouse_init`, released again on disable, USB suspend and sleep entry | `0x0800BD94` BRR, `0x0800D5AC` BSRR | pin read; role likely |
| `PB5` / `PB4` | PS/2 clock (falling-edge `EXTI`) and data for the pointing stick, open-drain bit-bang | `0x0800BD54`, `0x08015C54..0x08015CE2` | read; strings not re-verified |
| `PD2` | Battery-voltage divider enable, open-drain, active low, pulsed around 10 ADC samples on `PA0` | `0x0800D672` BRR, `0x0800D6B6` BSRR, `0x0800AD14` | pin read; role likely |
| `PC5` | USB VBUS detect (input), also wake pin `WKUP5` in standby (`VUSB On` string) | `0x0800D926`, IDR reads at `0x0800D952`, `0x0800D45C`, `0x0800D4EE` | read |
| `PB6` | Open-drain control line to the Bluetooth module: low early in boot, released at the end of board init, toggled by the DUT (Device Under Test / factory test) commands; `Exit DUT` leaves it low | `0x0800AE80`, `0x0800D8C8`, `0x0800D988`, `0x080123D2`, `0x0801242A..0x08012434` | pin read; role likely |
| `PB7` | EEPROM write-protect, driven low around page writes to the I2C EEPROM at 8-bit `0xA8` (7-bit `0x54`) on `I2C1` | `0x08014E40` | pin read; role likely |
| `PA13` | Driven low push-pull at boot (`0x0800D906`, `0x0800D90E`) and again before standby (`0x0800D2F2`), where the PWR pull-up register then holds it high. Never read, never toggled in run mode. Before `0x0800D8A8` runs it is SWD (`AF0`) with pull-up, i.e. high | `0x0801E760` table, PWR `PUCRA` | read; role open |
| `PA14` | Configured output and driven high in board init | `0x0800D8A8` | read; LED rail per [led-protocol.md](led-protocol.md) |
| `PA2` / `PA3` | `AF7` (USART2 to the nRF52) | `0x0800D8A8` | read |
| `PB8` / `PB9` | Analog in the board table; set to `AF4` open-drain with no pull, after 10 ms as floating inputs, by QMK `i2c_init` `0x08017420`, once per boot. Nothing else touches them | single caller `0x08014DFE` | read |
| `PB0..PB3` | Pad `INT` inputs, no pull, switched from the board defaults (`PB0` input with pull-up, `PB1`/`PB2` analog, `PB3` push-pull **output low**) by the setup thread `0x080163D0` about 2 s after the scheduler starts | `0x0801640A`, table `0x0801E784` | read |

**`PA13` is not a pad supply switch** (likely). The prober and RMK images never touch `PA13` (it is a reserved pin in `crates/hhkb-studio-re-board/src/gpio.rs`), so it stays at its reset state, SWD with pull-up, high. Stock drives it low. The pads work under both, so `PA13` cannot be a simple enable of the pad supply in either polarity. No other stock code cuts, cycles or resets pad power.

## Gesture pads

How stock drives the four CY8C4014 pads on `I2C1`. Register meanings and the pad side are in [touchpad-protocol.md](touchpad-protocol.md).

### Bus and driver

All items in this section are `(read)` unless tagged otherwise.

- **Speed.** `TIMINGR = 0x00704169` with `I2C1` clocked from the 80 MHz `SYSCLK` (`PLLCFGR = 0x01000A02` at `0x0801A784`, `CCIPR = 0x30015555` at `0x0801A79E`, its only write), about 400 kHz. The field layouts are from memory of the STM32L4 reference, so the exact rate is likely. Both I2C configs (`0x0801E26C` and `.data` `0x200011A8`) are identical.
- **No hardware timeout.** `TIMEOUTR` is never written, so a stretched clock is bounded only by each caller's software timeout. Before every transfer `i2cStart` toggles `CR1.PE` (soft reset of the STM32 side, which cannot free a slave holding `SCL`). A full RCC reset of `I2C1` happens only from STOP state, at first start and after the single `i2cStop` at sleep entry (`0x0800D5CC`).
- **Failure handling (ChibiOS I2Cv2).** NACK sends STOP and returns an error; bus error, arbitration loss and overrun return an error without STOP; a software timeout requests STOP and disables DMA; a 50 ms nominal BUSY wait precedes START. The QMK epilogue `0x08017410` maps every failure to `-1`.
- **Results are mostly ignored.** The pad read and write helpers `0x08016760` and `0x080167E4` overwrite the status with the unlock result, and the main touch read at `0x08016C46` is not checked. After a failed read the worker parses the snapshot it copied into the buffer before the read, not uninitialized memory. The only retries are on two host-command paths: 4 tries at `0x0800BF80` and 10 tries at `0x08012224`.
- **Time base caveat.** All timeouts are nominal ms at the default CPU-clock setting `0x24`. The OS tick is `TIM2` at 10 kHz, which scales with `HCLK`; `0x0800B62C` changes only the AHB prescaler. Real time is `nominal × 36 / setting`. USB suspend sets `1` (36× longer), the stop loop `5`.
- **Locking.** The pad wrappers take `i2cAcquireBus` plus the application mutex; the QMK wrappers (EEPROM) take no bus lock, but their callers take the same application mutex object (`0x200001CB`). Whether every EEPROM access holds it was not checked. (open)

### When stock talks to a pad

All items in this section are `(read)` unless tagged otherwise.

- **Touch reads are `INT`-driven only.** Four worker threads (`0x080170A8..0x080170EE`) start after 2 s nominal and call `0x08016B20(idx)` forever. The worker blocks with no timeout on a per-pad semaphore (`0x20008A08 + 12 × idx`) that only the pad's falling-edge `EXTI` callback (`0x0801633C`, `..60`, `..84`, `..A8`) signals. Edges that arrive while the worker is busy collapse into one. The callbacks ignore edges while byte `0x200001CA` is set, which only the stop loop does.
- **The read.** Register `0x17`, 16 bytes, 2400 ms timeout (`0x08016C38..0x08016C46`).
- **Typing guard.** When the pad has no touch in progress and a key is held (word `0x200000F0 = -1`) or was pressed within about 350 ms, or the previous ignored edge (any pad) was within about 200 ms, the worker records the time and returns with no I2C transfer (`0x08016B4A..0x08016B6C`, scaled by the clock setting via `0x08016AF0`). Boot primes that timestamp, so idle-pad edges within about 200 ms of the boot probe are dropped.
- **`INT` follow-up.** After the read, if the pad's `INT` pin still reads low, the worker writes register `0x00` and reads 1 byte into address 0 with a 4000 ms timeout (`0x08017048..0x08017070`). The STOP of that transfer releases the pad's `INT`.
- **Pair update.** On event type 5 the worker can write register `0x01` to both pads of a pair (0+1 or 2+3), including the partner that raised no `INT` (`0x08016F0A..0x08016F7E`, 2400 ms). `0x0801689C` scales the value by a float constant for pads 1 and 2.
- **Boot sequence** (`0x0800F6C8`, from `0x08012632`), unconditionally, without waiting for `INT`:
  1. `reg 0x00` to pads already marked present (a no-op on a cold boot, `.bss` is zero);
  2. `reg 0x07 = 0` to all four (`0x0800DF24(0)`, 6000 ms each);
  3. `reg 0x08 = 0x18, 0x23, 0x23, 0x18` (2500 ms);
  4. `reg 0x01` scale (1500 ms);
  5. probe read of `reg 0x00`, 17 bytes, 160 ms; failure prints `Touch Port:%d Error`, clears the pad's present bit and skips its consumer thread, with no retry (`0x0800F8A0..0x0800F946`);
  6. `reg 0x00` from a shared byte `0x20008824` (one bit per pad), 1500 ms (`0x0800F244`).
- **Register `0x07` writes.** `4` on USB suspend (`0x0800BE8C`), before stop or standby (`0x0800D5BA`) and on the battery path (`0x0800F190`); `5` on USB resume to config-enabled pads (`0x0800BEC8`); `5`/`4` when a pad is enabled/disabled in the configuration (`0x0800CCFC`, `0x0800F3D2`, `0x0800F418`, `0x0800F46A`, `0x08012204`); `0` at boot and `7` before the mode-2 reboot (`0x0800DF24`). Stock never writes `1`, `2`, `3` or `6`.
- **Other writes.** `reg 0x09` (`0x3C`, `0x1E` or `0x0F`, chosen by keycode, `0x08010754..0x08010774`), `reg 0x08` re-checked and rewritten to `0x18` at `0x0800C638`, and any register from the host command at `0x08012244`.
- **USB suspend and resume.** The USB ISR (`0x0801BF20`) sets flags after more than 5 s of suspend; the main loop then writes `reg 0x07 = 4` to all pads, turns the pointing stick off and sets the CPU clock to 1; resume restores the clock, writes `5` and re-enables the stick. Both sides require flag `0x20008818 == 0` (meaning open).
- **MCU sleep.** `0x0800D55C(mode, ...)` prints `Mode: %d reason:%d`, releases `PA1`, writes `reg 0x07 = 4` to all four pads (6 s nominal each, so a stuck bus delays sleep by about 24 s), calls `i2cStop`, then enters the stop loop (mode 2, pad `INT` ignored) or standby (mode 3). Every exit is a full MCU reset, so the pads see the boot sequence again. The low-power mode bits written (`PWR_CR1 |= 4`) may select Shutdown rather than Standby on the L4. (read; the mode name is from memory, open)

### What stock does not do

(read) No bus recovery (no `SCL` pulsing, no re-init after an error; `i2c_init` runs once), no retry of the touch read, no pad reset line, no pad power control, and no use of pad register `0x04`. A pad holding `SCL` low would make every `I2C1` transfer (pads and EEPROM) run out its full timeout, and nothing in stock would clear it. That last statement is inferred from the absence of code. (likely)
