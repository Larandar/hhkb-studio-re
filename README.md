# HHKB Studio reverse engineering dossier

Hardware notes, protocol specs, board photos, and flashing tools taken off a production HHKB Studio US unit, model PD-ID100 rev A2. PFU's internal codename for the board is "Mocha".

Everything here comes from probing this unit directly or from decompiling PFU's public Keymap Tool v1.1.2 (`HHKBStudioKeymapTool_112.exe`) and B0.09 firmware (`PD-ID100_B009_US.bin`). I dumped PFU's bootloader from `0x08000000..0x08008400` (33,792 bytes, CRC-32 `181df4b9`) to verify it, but it is PFU's code and stays out of this archive.

## Contents

| Path | What is inside |
| --- | --- |
| [docs/hardware.md](docs/hardware.md) | MCU, flash map, PCB silkscreens, key matrix, SWD pads, SW1, Bluetooth, gesture pads |
| [docs/firmup-protocol.md](docs/firmup-protocol.md) | USB HID `F7`/`F6` firmware-update protocol and container format |
| [docs/flash-path.md](docs/flash-path.md) | Reversible STM32 flashing under RDP 1, hardware tests, SW1 recovery |
| [docs/stock-firmware.md](docs/stock-firmware.md) | Static disassembly of PFU B0.09 `MAIN` at `0x08008400` |
| [docs/firmware.md](docs/firmware.md) | Custom STM32 firmware, bootloader failsafes, prober AT commands |
| [docs/i2c-lease.md](docs/i2c-lease.md) | Pad I2C bus lease between RMK and the AT console |
| [docs/media-index.md](docs/media-index.md) | Index of board trace maps, touchpad photos, and SWD crops |
| [media/](media/) | High-res board trace maps, touchpad shots, SWD crops |
| [captures/](captures/) | Live `hhkb-studio-re-prober` outputs (`info.yml`, `survey.yml`, `pairs.yml`, `help.txt`) |
| [toolkit/](toolkit/) | Nushell 0.117 CLI for flashing, building, ELF packing, trace maps, and DFU dumps |
| [crates/](crates/) | Workspace crates: `hhkb-studio-re-flasher`, `hhkb-studio-re-board`, `hhkb-studio-re-prober`, `hhkb-studio-re-rmk` |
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
- Dumping `0x08000000..0x08008400` over the prober matches the CRC-32 computed on the MCU (`181df4b9`).
- SW1 under the space bar resets the chip via NRST on a short tap and boots ST's ROM DFU (`0483:df11`) on a 5-second hold.

## Open questions

Every remaining unknown sits inside PFU's bootloader at `0x08000000..0x08008400` and needs a bootloader disassembly:

1. **App trailer check.** Stock `MAIN` ends in 22 extra bytes: a valid 16-byte DFU `UFD` suffix, version `02 24`, and four mystery bytes `13 c7 de 35`. Those four bytes did not match standard CRC-32 polynomials, Adler-32, or simple sums and XORs over the obvious ranges. Zeroing them does not stop the app from booting, so it is still unclear what generates them or what the bootloader validates before jumping to `0x08008400`.
2. **Internal bus relay.** The STM32 proxies updates for the nRF52 (`FirmType 1`) and the four Cypress gesture pads (`FirmType 2..5`). USB captures cannot see how those frames cross the internal buses or whether the secondary chips check signatures.
3. **Bootloader entry words.** Stock firmware writes `0xAEDEAEDE` to `0x2000FFF8` and `0x0D15EA5E` to `0x2000FFFC`, then triggers `SYSRESETREQ`. Both constants are built with `movw`/`movt`. Disassembly has to confirm which word the bootloader actually reads, what values it accepts, and whether it checks any GPIO or key combo on reset.

## Quick start

See [crates/README.md](crates/README.md) for the full build instructions. From the repo root:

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
