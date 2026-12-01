# HHKB Studio custom firmware

Custom `embassy-stm32` firmware for the HHKB Studio's STM32L433RCT6, linked at `0x08008400` to boot under PFU's HID bootloader.

| Crate | Output | Role |
| --- | --- | --- |
| `crates/hhkb-studio-re-board/` (`hhkb-studio-re-board`) | library | Linker map, clocks, bootloader handover, failsafes, raw GPIO, matrix pin map, I2C lease |
| `crates/hhkb-studio-re-prober/` (`hhkb-studio-re-prober`) | `out/hhkb-studio-re-prober.bin` | Diagnostic firmware with a USB CDC AT console on `1209:0001` |
| `crates/hhkb-studio-re-rmk/` (`hhkb-studio-re-rmk`) | `out/hhkb-studio-re-rmk.bin` | Wired-only RMK 0.9 keyboard firmware for the key matrix and mouse buttons |

`hhkb-studio-re-prober` has run on hardware. It boots at `0x08008400`, answers AT commands over USB serial, dumped PFU's bootloader (`0x08000000..0x08008400`, CRC-32 `181df4b9`), and hands itself back to PFU's bootloader on `AT+BOOT`. `hhkb-studio-re-rmk` builds and passes `fw plan`, but has not been flashed to the board yet.

Pin assignments, scan polarity, stock keymap, and bootloader handover addresses come from [stock-firmware.md](stock-firmware.md).

## Building

All three firmware crates are members of the root [Cargo.toml](../Cargo.toml) workspace. Build and pack both images from the repo root with the toolkit:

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
| No USB enumeration | After 20 s without enumeration, the image enters PFU's bootloader; a power-only charger always triggers this |
| Panic or HardFault | Both fault handlers write the magic words and reset into PFU's bootloader |
| Early crash or stuck image | Hold SW1 under the space bar for 5 s to enter ST ROM DFU (`0483:df11`); see [flash-path.md](flash-path.md) |

Because `hhkb-studio-re-rmk` treats any held key at power-on as a bootloader request, a stuck switch or a keyboard lying face-down will not start keyboard mode.

Next up in `crates/hhkb-studio-re-board/src/boot.rs`: catch a bare `PINRSTF` flag from a short SW1 tap in `boot::early` and jump straight to PFU's bootloader. That gives every image a keyless hardware escape without touching ROM DFU.

## Prober AT commands

`hhkb-studio-re-prober` opens a USB CDC serial port on `1209:0001`. Numbers are hex unless marked decimal. `toolkit fw probe <verb> [args]` wraps these commands and parses the replies, or you can type them in any serial terminal (`AT+HELP` lists them all).

| Command | Action |
| --- | --- |
| `AT+INFO` | Prints UID, flash size, VTOR, `RCC_CSR` reset flags, option bytes, RDP level, PCROP, and WRP registers |
| `AT+DUMP=<addr>,<len>` | Hex dump of flash, system memory, or SRAM ending in a CRC-32; `toolkit fw probe dump ... --out file` writes raw bytes |
| `AT+SURVEY` | Reads every free GPIO under internal pull-up then pull-down to spot externally driven or pulled lines |
| `AT+MATRIX` | Streams live `+KEY` events using the stock scan method and legend until you send any byte |
| `AT+PAIRS` | Pulls each of the 22 matrix pins low in turn and lists any pins that follow |
| `AT+I2CLEASE=<ms>` | Takes the pad I2C bus for `ms` in decimal; `0` releases it. See [i2c-lease.md](i2c-lease.md) |
| `AT+SCAN=<sda>,<scl>` | Probes I2C addresses `0x08..0x77`; needs a lease and refuses if either line is not idling high |
| `AT+READ=<sda>,<scl>,<addr>,<n>` | Reads `n` bytes (`n <= 32`) from the addressed I2C device |
| `AT+BOOT` / `AT+RESET` | Re-enters PFU's HID bootloader / plain system reset |

Electrically, `hhkb-studio-re-prober` only uses inputs with internal pulls and open-drain low outputs. It never drives a pin push-pull high, never touches `PA11..PA14`, `PH0`, or `PH1`, and has no `AT+WRITE` command so it cannot accidentally drop a Cypress touchpad into its bootloader.

On NixOS, import `nixosModules.default` from [flake.nix](../flake.nix) ([nixos/hhkb-studio.nix](../nixos/hhkb-studio.nix)) to install `hhkb-studio-re-flasher` and the udev `uaccess` rules for `04fe:0016`, `04fe:0015`, `0483:df11`, and `1209:0001`. On other Linux distributions, add equivalent `TAG+="uaccess"` udev rules or run the toolkit with `--elevate run0` or `--elevate sudo`.

## Architecture notes

- **Clocks.** The core runs on MSI at 16 MHz and USB runs on HSI48 trimmed from USB SOF. Leaving the external 12 MHz crystal off avoids a crystal-startup hang before USB enumerates.
- **Flash ceiling.** `crates/hhkb-studio-re-board/memory.x` caps images at `0x08008400..0x0802F000`. Stock firmware points to `0x0802F000` for settings, so keeping RMK storage and Vial off preserves stock settings when you reflash stock.
- **USB VID:PID.** Both images use `1209:0001` (pid.codes test ID) instead of `04fe:0016` so PFU's tools do not mistake them for stock firmware. Pick a real ID before publishing binaries.
- **Matrix polarity.** Stock pulls open-drain rows low and reads pulled-up columns. RMK scans active-high, so `hhkb-studio-re-rmk` drives columns as outputs and reads rows with pull-downs. Physical diode direction (`COL2ROW`) stays the same.
- **Keymap.** `crates/hhkb-studio-re-rmk/src/keymap.rs` copies stock layers 0 and 1. Stock's middle mouse button (`MO(2)`) and right button (`0xF6`) map to mouse buttons 3 and 2 here.

## Still unimplemented

- Gesture pads (I2C), pointing stick (PS/2), nRF52 Bluetooth link (USART2), LEDs, DIP switches, and battery reporting.
- RMK's `Bootloader` keycode on STM32, which currently resets instead of writing PFU's magic words.
- Forwarding PFU's firmup frames to the nRF52 and Cypress touchpads on their internal buses. Reflash stock `MAIN` before running PFU's updater.
- Persistent keymap storage and Vial, which wait on confirming a safe flash region.
