# HHKB Studio custom firmware

Custom `embassy-stm32` firmware for the HHKB Studio's STM32L433RCT6, linked at `0x08008400` to boot under PFU's HID bootloader.

| Crate | Output | Role |
| --- | --- | --- |
| `crates/hhkb-studio-re-board/` (`hhkb-studio-re-board`) | library | Linker map, clocks, bootloader handover, failsafes, raw GPIO, matrix pin map, I2C lease |
| `crates/hhkb-studio-re-prober/` (`hhkb-studio-re-prober`) | `out/hhkb-studio-re-prober.bin` | Diagnostic firmware with a USB CDC AT console on `1209:0001` |
| `crates/hhkb-studio-re-proto/` (`hhkb-studio-re-proto`) | library | Host-tested logic with no hardware or firmware types: pad frame parser and poll state machine, zone recognizer, Bluetooth codec, pad bootloader codec |
| `crates/hhkb-studio-re-rmk/` (`hhkb-studio-re-rmk`) | `out/hhkb-studio-re-rmk.bin` | RMK 0.9 keyboard firmware: key matrix, gesture pads as keys and USB MIDI, Bluetooth presence check, AT console |
| `crates/hhkb-studio-re-tp/` (`hhkb-studio-re-tp`) | `.cyacd` via `nu toolkit/cli/fw/pad.nu pack-minimal` | Standalone workspace crate for custom CY8C4014 pad firmware, never run on a pad; see [cy8c4014-custom-fw.md](cy8c4014-custom-fw.md) |

Both STM32 images (`prober` and `rmk`) have run on hardware. `hhkb-studio-re-prober` boots at `0x08008400`, answers AT commands over USB serial, dumps flash, and hands itself back to PFU's bootloader on `AT+BOOT`. `hhkb-studio-re-rmk` enumerates as keyboard, composite mouse/media/system, USB MIDI, and serial console (Vial / raw HID is disabled in `Cargo.toml`). The three buttons under the space bar and the four pads work; testing ran without key switches fitted, so typing on real switches is still untested.

Pin assignments, scan polarity, stock keymap, and bootloader handover addresses come from [stock-firmware.md](stock-firmware.md).

## Building

The four STM32-side crates (`board`, `prober`, `proto`, `rmk`) plus the host `flasher` are members of the root [Cargo.toml](../Cargo.toml) workspace (`hhkb-studio-re-tp` has its own workspace in `crates/hhkb-studio-re-tp/Cargo.toml`). Build and pack both STM32 images from the repo root with the toolkit:

```sh
nu toolkit/mod.nu fw build             # compiles both targets and packs them into out/
nu toolkit/mod.nu fw plan prober       # dry-run report plan, no device I/O
```

The root `rust-toolchain.toml` pins stable Rust with the `thumbv7em-none-eabihf` target, which `nix develop` also supplies. `toolkit fw build` passes `--target thumbv7em-none-eabihf` explicitly so bare `cargo build` and `cargo test` at the repo root stay on the host flasher (`hhkb-studio-re-flasher`).

`toolkit/lib/pack.nu` packs each ELF in Nushell. It extracts `PT_LOAD` segments, checks the vector table and flash bounds (`0x08008400..0x0802F000`), and appends the 22-byte trailer matching stock `MAIN` (pass `--no-trailer` to leave it off).

Because the MCU ships at RDP level 1, SWD cannot program or debug flash. Until RDP is regressed, the prober's USB CDC console is the only window into a running image.

## Getting back to PFU's bootloader

PFU's HID bootloader on `04fe:0015` is the normal way to replace firmware. Every failure path in `hhkb-studio-re-board` writes `0xAEDEAEDE` to `0x2000FFF8` and `0x0D15EA5E` to `0x2000FFFC`, then fires `SYSRESETREQ`:

| Condition | What happens |
| --- | --- |
| Explicit request | `AT+BOOT` on `hhkb-studio-re-prober`, or holding any key while plugging in USB on `hhkb-studio-re-rmk` |
| App hang | The 8-second independent watchdog starts before clock setup; after a watchdog reset, the next boot sees `IWDGRSTF` and enters PFU's bootloader |
| No USB enumeration | After 20 s without enumeration, the image enters PFU's bootloader; a power-only charger or standalone battery/Bluetooth use triggers this until `PC5` (VBUS detect) gates the timeout |
| Panic or HardFault | Both fault handlers write the magic words and reset into PFU's bootloader |
| Early crash or stuck image | Hold SW1 under the space bar for 5 s to enter ST ROM DFU (`0483:df11`); see [flash-path.md](flash-path.md) |

Because `hhkb-studio-re-rmk` treats any held key at power-on as a bootloader request, a stuck switch or a keyboard lying face-down will not start keyboard mode. The check covers matrix rows 0 to 5 only: position (row 6, column 4) reads closed with nothing pressed, most likely a DIP switch, and sent every boot to the bootloader until row 6 was left out.

Next up in `crates/hhkb-studio-re-board/src/boot.rs`: catch a bare `PINRSTF` flag from a short SW1 tap in `boot::early` and jump straight to PFU's bootloader. That gives every image a keyless hardware escape without touching ROM DFU.

## Prober AT commands

`hhkb-studio-re-prober` opens a USB CDC serial port on `1209:0001`. Numbers are hex unless marked decimal. `toolkit fw probe <verb> [args]` wraps these commands and parses the replies, or you can type them in any serial terminal (`AT+HELP` lists them all).

| Command | Action |
| --- | --- |
| `AT+INFO` | Prints UID, flash size, VTOR, `RCC_CSR` reset flags, option bytes, RDP level, PCROP, and WRP registers |
| `AT+DUMP=<addr>,<len>` | Hex dump of flash, system memory, or SRAM ending in a CRC-32; `toolkit fw probe dump ... --out file` writes raw bytes |
| `AT+SURVEY` | Reads every free GPIO under internal pull-up then pull-down to spot externally driven or pulled lines |
| `AT+WATCH=<p1>[,<p2>...]` | Streams floating-input GPIO edges (`+EDGE: ms= pin= val=`) until any byte arrives |
| `AT+MATRIX` | Streams live `+KEY` events using the stock scan method and legend until you send any byte |
| `AT+PAIRS` | Pulls each of the 22 matrix pins low in turn and lists any pins that follow |
| `AT+I2CLEASE=<ms>` | Takes the pad I2C bus for `ms` in decimal; `0` releases it. See [i2c-lease.md](i2c-lease.md) |
| `AT+SCAN=<sda>,<scl>` | Probes I2C addresses `0x08..0x77`; needs a lease and refuses if either line is not idling high |
| `AT+READ=<sda>,<scl>,<addr>,<n>` | Reads `n` bytes (`n <= 32`) from the addressed I2C device |
| `AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>` | Writes 1-byte register select `<reg>`, then repeated-START reads `n` bytes (`n <= 32`) |
| `AT+I2CWATCH=<sda>,<scl>,<addr>,<n>[,<ms>]` | Diff-streaming `AT+READ` loop until any byte arrives or lease expires |
| `AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]` | Diff-streaming `AT+WRRD` loop until any byte arrives or lease expires |
| `AT+BOOT` / `AT+RESET` (`AT+RST`) | Re-enters PFU's HID bootloader / plain reset of the STM32; pads and the Bluetooth module keep running |
| `AT+BTSEND`, `AT+BTLISTEN`, `AT+BTQ` | Raw exchanges with the Bluetooth module on `USART2`; see [bt-protocol.md](bt-protocol.md) |
| `AT+PADID`, `AT+PADBL...`, `AT+PADINTHOLD` | Front Left pad identity and bootloader commands; see [pad-flasher.md](pad-flasher.md) |
| `AT+LEDTEST[=<test>[,opts]]` | Drives the status LEDs; see [led-protocol.md](led-protocol.md) and [counter-test-protocol.md](counter-test-protocol.md) |

Electrically, `hhkb-studio-re-prober` uses inputs with internal pulls and open-drain low outputs, with one exception: `AT+LEDTEST`. It drives `PA14`, the LED rail gate and `SWCLK`, push-pull, and puts `PA4..PA10` in open-drain output. Its diagnostic counter-test steps (`sel`, `bright`, `rail`, `leak`) also put select or color pins briefly in push-pull, input, or analog states, and log every step. See [led-protocol.md](led-protocol.md#shutdown) for the shutdown contract (`PA14` low then `AF0` pull-down, `PA4..PA10` kept open-drain released until rail-off voltage is confirmed ≈0 V). The prober never touches `PA11..PA13`, `PH0`, or `PH1`. It has no `AT+WRITE` command, so it cannot accidentally drop a Cypress touchpad into its bootloader.

On NixOS, import `nixosModules.default` from [flake.nix](../flake.nix) ([nixos/hhkb-studio.nix](../nixos/hhkb-studio.nix)) to install `hhkb-studio-re-flasher` and the udev `uaccess` rules for `04fe:0016`, `04fe:0015`, `0483:df11`, and `1209:0001`. On other Linux distributions, add equivalent `TAG+="uaccess"` udev rules or run the toolkit with `--elevate run0` or `--elevate sudo`.

## Architecture notes

- **Clocks.** The core runs on MSI at 16 MHz and USB runs on HSI48 trimmed from USB SOF. Leaving the external 12 MHz crystal off avoids a crystal-startup hang before USB enumerates.
- **Flash ceiling.** `crates/hhkb-studio-re-board/memory.x` caps images at `0x08008400..0x0802F000`. Stock firmware points to `0x0802F000` for settings, so keeping RMK storage and Vial off preserves stock settings when you reflash stock.
- **USB VID:PID.** Both images use `1209:0001` (pid.codes test ID) instead of `04fe:0016` so PFU's tools do not mistake them for stock firmware. Pick a real ID before publishing binaries.
- **Matrix polarity.** Stock pulls open-drain rows low and reads pulled-up columns. RMK scans active-high, so `hhkb-studio-re-rmk` drives columns as outputs and reads rows with pull-downs. Physical diode direction (`COL2ROW`) stays the same. Confirm that the row 6 DIP switches (`SW2`) have series diodes (or keep inactive columns Hi-Z) before flipping multiple DIP switches under active-high push-pull scanning.
- **Keymap.** `crates/hhkb-studio-re-rmk/src/keymap.rs` copies stock layers 0 and 1 on the stock matrix positions. Rows 7 to 10 are virtual, one per pad; see [touchpad-zones.md](touchpad-zones.md).
- **RMK console.** The RMK image carries the shared commands (`INFO`, `DUMP`, `I2CLEASE`, `SCAN`, `READ`, `WRRD`, `I2CWATCH`, `REGWATCH`, `BOOT`, `RESET`) plus `AT+PADSTAT` (pad task counters, bus pin modes and levels), `AT+PADZONE` (last 16 gestures) and `AT+BTSTAT` (Bluetooth link state and last frames).
- **Parked pins read low.** A GPIO in analog mode reads 0 whatever its level. `AT+PADSTAT` prints the pin modes for that reason: `scl=0 sda=0` with mode 3 means nobody owns the bus, not that it is jammed.

## Still unimplemented

- Pointing stick (PS/2), LEDs, DIP switches and battery reporting.
- Bluetooth beyond the presence check: no HID reports are sent over `USART2`, and the pairing and link commands are undecoded.
- Pad modes: every touch sends both its key gesture and MIDI; there is no way to switch one off.
- RMK's `Bootloader` keycode on STM32, which currently resets instead of writing PFU's magic words.
- Forwarding PFU's firmup frames to the nRF52 and Cypress touchpads on their internal buses. Reflash stock `MAIN` before running PFU's updater.
- Persistent keymap storage and Vial, which wait on confirming a safe flash region.
