# HHKB Studio reverse engineering dossier

Hardware notes, protocol specs, board photos, and flashing tools taken off a production HHKB Studio US unit, model PD-ID100 rev A2. PFU's internal codename for the board is "Mocha".

Everything here comes from probing this unit directly or from decompiling PFU's public Keymap Tool v1.1.2 (`HHKBStudioKeymapTool_112.exe`) and B0.09 firmware (`PD-ID100_B009_US.bin`). PFU's bootloader (`0x08000000..0x08005FFF`, followed by blank flash and a 16-byte app record at `0x08008000`; see [docs/flash-path.md](docs/flash-path.md)) was dumped to verify it, but it is PFU's code and stays out of this archive.

## Confidence tags

Documents in `docs/` tag claims by source: `(observed)` seen on hardware on this unit, `(read)` read from firmware disassembly or static tables, `(vendor)` stated in an official ST or Infineon/Cypress document, `(likely)` inferred from surrounding evidence, `(estimate)` unmeasured calculation or target, `(plan)` design intent not yet tested on hardware, and `(open)` unresolved. [docs/rdp-unlock-runbook.md](docs/rdp-unlock-runbook.md) also uses `(ST)` and `(src)` for ST manuals and `dfu-util 0.11` source.

## Contents

| Path | What is inside |
| --- | --- |
| [docs/hardware.md](docs/hardware.md) | MCU, flash map, PCB silkscreens, key matrix, SWD pads, SW1, Bluetooth, gesture pads |
| [docs/firmup-protocol.md](docs/firmup-protocol.md) | USB HID `F7`/`F6` firmware-update protocol and container format |
| [docs/flash-path.md](docs/flash-path.md) | Reversible STM32 flashing under RDP 1, hardware tests, SW1 recovery |
| [docs/rdp-unlock-runbook.md](docs/rdp-unlock-runbook.md) | RDP 1 → 0 unlock over ST ROM DFU with `dfu-util`, full-flash restore, brick hazards and failure table |
| [docs/stock-firmware.md](docs/stock-firmware.md) | Static disassembly of PFU B0.09 `MAIN` at `0x08008400` |
| [docs/firmware.md](docs/firmware.md) | Custom STM32 firmware, bootloader failsafes, prober AT commands |
| [docs/i2c-lease.md](docs/i2c-lease.md) | Pad I2C bus lease between RMK and the AT console |
| [docs/touchpad-protocol.md](docs/touchpad-protocol.md) | CY8C4014 gesture pad wiring, EZI2C register map, refresh rates, and MIDI roadmap |
| [docs/touchpad-zones.md](docs/touchpad-zones.md) | Pad zones, taps, holds and slide steps as keymap entries in RMK |
| [docs/cy8c4014-custom-fw.md](docs/cy8c4014-custom-fw.md) | Custom pad firmware: memory map, registers, what must be established first |
| [docs/pad-flasher.md](docs/pad-flasher.md) | Pad bootloader protocol, the Front Left flasher and its safety gates, first-use procedure and results |
| [docs/led-protocol.md](docs/led-protocol.md) | 4×3 multiplexed RGB LEDs (`PA4..PA7` × `PA8..PA10`): spec derived from stock firmware disassembly and hardware tests, with open hypotheses marked |
| [docs/bt-protocol.md](docs/bt-protocol.md) | STM32 ↔ nRF52 Bluetooth `USART2` frame protocol, derived from stock STM32 and nRF52 disassembly; sync bytes, version and address queries observed on hardware |
| [docs/counter-test-protocol.md](docs/counter-test-protocol.md) | Hardware counter-tests that settle open LED, Bluetooth, pad-bus and pad-firmware claims, and the method for running them |
| [docs/media-index.md](docs/media-index.md) | Index of board trace maps, touchpad photos, and SWD crops |
| [media/](media/) | High-res board trace maps, touchpad shots, SWD crops |
| [captures/](captures/) | Live `hhkb-studio-re-prober` outputs (`info.yml`, `survey.yml`, `pairs.yml`, `help.txt`) |
| [toolkit/](toolkit/) | Nushell 0.117 CLI for flashing, building, ELF packing, trace maps, and DFU dumps |
| [crates/](crates/) | Root workspace crates (`hhkb-studio-re-flasher`, `hhkb-studio-re-board`, `hhkb-studio-re-prober`, `hhkb-studio-re-proto`, `hhkb-studio-re-rmk`) plus standalone `hhkb-studio-re-tp` |
| [out/](out/) | Packed firmware images (`hhkb-studio-re-prober.bin`, `hhkb-studio-re-rmk.bin`) |
| [nixos/hhkb-studio.nix](nixos/hhkb-studio.nix) | NixOS module installing `hhkb-studio-re-flasher`, `dfu-util`, `usbutils`, and udev `uaccess` rules |
| [Cargo.toml](Cargo.toml) | Root Rust workspace; defaults to `hhkb-studio-re-flasher`, builds STM32 crates for `thumbv7em-none-eabihf` |
| [flake.nix](flake.nix) | Nix flake exporting `hhkb-studio-re-flasher`, `hhkb-studio-re-prober`, `hhkb-studio-re-rmk`, `firmware`, `udev-rules`, `nixosModules.default`, `overlays.default`, and `devShells.default` |

## What we found

The HHKB Studio runs on an STM32L433RCT6 with readout protection set to level 1, `OPTR` low byte `0xBB`. At first glance that looks like a dead end for custom firmware. RDP 1 locks SWD and ST's ROM DFU out of flash, so the obvious way in would be an RDP regression that mass-erases the chip and wipes PFU's bootloader for good.

Decompiling PFU's Keymap Tool showed a much better path. PFU's own HID bootloader sits in `0x08000000..0x08008400` and writes application images starting at `0x08008400` over a 64-byte vendor HID interface on `04fe:0015`. It checks frames with 8-bit additive checksums and does no signature check at all. You can flash custom STM32 firmware, keep PFU's bootloader untouched, and flash stock `MAIN` back whenever you want.

## Confirmed on hardware

All five of these ran on the PD-ID100 rev A2 unit:

- Stock B0.09 `MAIN` reflashes over `04fe:0015` and boots back into normal application mode on `04fe:0016`.
- `hhkb-studio-re-prober` boots at `0x08008400`, brings up a USB CDC AT console on `1209:0001`, and hands control back to PFU's bootloader on `AT+BOOT`.
- Zeroing the four unknown bytes at the end of the stock 22-byte trailer (`13 c7 de 35`) still boots.
- Dumping `0x08000000..0x08008400` over the prober matches the CRC-32 computed on the MCU (`181df4b9` with the initial prober build; the 16-byte app record at `0x08008000` changes on every app flash, see [docs/flash-path.md](docs/flash-path.md#app-record-at-0x08008000)).
- SW1 under the space bar resets the chip via NRST on a short tap and boots ST's ROM DFU (`0483:df11`) on a 5-second hold.

## Open questions

These remaining STM32 bootloader unknowns need further disassembly of `0x08000000..0x08005FFF` (the Cypress pad bootloader relay in that region is already disassembled in [docs/pad-flasher.md](docs/pad-flasher.md)):

1. **App trailer check.** Stock `MAIN` ends in 22 extra bytes: a standard 16-byte USB DFU (`UFD`) suffix, version `02 24`, and four mystery bytes `13 c7 de 35`. Those four bytes did not match standard CRC-32 polynomials, Adler-32, or simple sums and XORs over the obvious ranges. Zeroing them does not stop the app from booting, so it is still unclear what generates them or what the bootloader validates before jumping to `0x08008400`.
2. **nRF52 bus relay.** The STM32 proxies updates for the nRF52 (`FirmType 1`) as well as the four Cypress gesture pads (`FirmType 2..5`). The Cypress I2C relay is disassembled in [docs/pad-flasher.md](docs/pad-flasher.md); the nRF52 relay and whether the nRF52 checks signatures remain open.
3. **Bootloader entry words.** Stock firmware writes `0xAEDEAEDE` to `0x2000FFF8` and `0x0D15EA5E` to `0x2000FFFC`, then triggers `SYSRESETREQ`. Both constants are built with `movw`/`movt`. Disassembly still needs to confirm whether `0x2000FFF8` is required and whether the bootloader checks any GPIO or key combo on reset.

## Customization pipeline

The work splits into three phases so you can stop at whatever level of risk you want:

| Phase | Scope | Reversibility | What it unlocks |
| --- | --- | --- | --- |
| **Phase 1** | Custom STM32 app only (`0x08008400+`) | Reversible via `fw restore` (keeps PFU bootloader, stock nRF52, stock CY8C4014) | Custom RMK (Rust keyboard firmware) image (`hhkb-studio-re-rmk`), keymaps/layers, I2C touchpads polled while touched (centroid + two-finger mask; >=67 updates/s measured), wired USB MIDI; RGB LEDs and full 4-slot Bluetooth HID over `USART2` planned (presence check implemented) |
| **Phase 2** | Custom STM32 bootloader + app (`0x08000000+`) | Requires RDP 1 → 0 mass-erase via ST ROM DFU (wipes PFU bootloader unless restored from a full-flash snapshot, see [docs/rdp-unlock-runbook.md](docs/rdp-unlock-runbook.md)) | Full 256 KiB STM32 flash, open-source STM32 bootloader, unlocked SWD debugging (`T15`/`T16`) |
| **Phase 3** | Custom `CY8C4014` touchpad & `nRF52` Bluetooth firmware | Pad `.cyacd` expected to be reversible via stock PSoC 4 bootloader (untested); nRF52 DFU signature check TBD | Target 100 to 250 Hz wired pad scanning (unmeasured), runtime-switchable on-chip MIDI/DSP modes (`crates/hhkb-studio-re-tp/`), wireless BLE MIDI, NKRO over BLE, open-source radio stack |

## Quick start

See [crates/README.md](crates/README.md) for the full build instructions, [Reference firmware](#reference-firmware) below for downloading `PD-ID100_B009_US.bin`, and [docs/firmware.md](docs/firmware.md) for udev access rules (or pass `--elevate sudo` / `--elevate run0`). From the repo root, with the keyboard plugged in running stock firmware (`04fe:0016`):

```sh
nix develop                            # optional: Rust + thumbv7em-none-eabihf, nu, dfu-util
cargo build --release                  # builds target/release/hhkb-studio-re-flasher
nu toolkit/mod.nu fw unpack PD-ID100_B009_US.bin  # writes out/mcu-stock.bin, bt.bin, tp1..4.cyacd
nu toolkit/mod.nu fw flash prober
# power-cycle the keyboard, then:
nu toolkit/mod.nu fw probe info
nu toolkit/mod.nu fw probe boot
nu toolkit/mod.nu fw restore
```

## Reference firmware

All stock addresses and tables in this dossier come from PFU B0.09 (`PD-ID100_B009_US.bin`), downloaded from [happyhackingkb.com/download](https://happyhackingkb.com/download/). The container packs six sections: `MAIN` for the STM32 at `0x08008400`, `BT` for the nRF52 at `0x00019000` above a SoftDevice, and `TP1` through `TP4` as Cypress `.cyacd` images for the gesture pads. PFU's STM32 bootloader (`0x08000000..0x08008400`) is not in the public download; it exists only on the chip.

Extract all six sections with `nu toolkit/mod.nu fw unpack PD-ID100_B009_US.bin` (or `target/release/hhkb-studio-re-flasher unpack PD-ID100_B009_US.bin out/`), or pull a single section with `hhkb-studio-re-flasher extract PD-ID100_B009_US.bin <out> --section MCU|BT|TP1..TP4`.

PFU has published five versions for each layout, B0.05 to B0.09 for US (`PD-ID100_B0xx_US.bin`) and the matching `PD-ID120_B2xx_JP.bin` for JIS, all still served from the same download path. Across those ten containers only `MAIN` changes. The four pad images are byte-identical in every one, US and JIS. The `BT` image is the same in all five US containers and the same in all five JIS containers, but differs between the two layouts. PFU's files are not kept in this repository; `out/` holds them only after you run the unpack step.
