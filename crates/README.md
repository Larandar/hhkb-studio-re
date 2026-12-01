# Rust crates

All four crates sit flat under `crates/` as members of the root [Cargo.toml](../Cargo.toml) workspace. The Nushell CLI sits at the repo root in [../toolkit/](../toolkit/).

## Layout

| Directory | Package | Target | Role |
| --- | --- | --- | --- |
| [hhkb-studio-re-flasher/](hhkb-studio-re-flasher/) | `hhkb-studio-re-flasher` | Linux host | `hidraw` flasher for the Studio `F7`/`F6` firmup protocol; default workspace member |
| [hhkb-studio-re-board/](hhkb-studio-re-board/) | `hhkb-studio-re-board` | STM32L433RCT6, `no_std` | Shared board library: linker map, clocks, bootloader handover, failsafes, GPIO, matrix, I2C lease |
| [hhkb-studio-re-prober/](hhkb-studio-re-prober/) | `hhkb-studio-re-prober` | STM32L433RCT6, `no_std` | Diagnostic firmware with a USB CDC AT console on `1209:0001` |
| [hhkb-studio-re-rmk/](hhkb-studio-re-rmk/) | `hhkb-studio-re-rmk` | STM32L433RCT6, `no_std` | Wired-only RMK 0.9 keyboard firmware for the key matrix and mouse buttons |

## Building and running

Enter the Nix dev shell, or use a local Rust toolchain matching `rust-toolchain.toml`, then build and test the host flasher from the repo root:

```sh
nix develop
cargo build --release                  # target/release/hhkb-studio-re-flasher
cargo test                             # hhkb-studio-re-flasher unit tests
```

Or build the flasher and STM32 firmware images directly as Nix packages:

```sh
nix build .#hhkb-studio-re-flasher
nix build .#hhkb-studio-re-prober
nix build .#hhkb-studio-re-rmk
nix build .#firmware                   # both packed .bin images + .sha256
```

Build both STM32 images and pack them into `out/` through the toolkit:

```sh
nu toolkit/mod.nu fw build
```

Unpack PFU's public firmware container (`PD-ID100_B009_US.bin`) into `out/mcu-stock.bin`, `out/bt.bin`, and `out/tp1.cyacd` through `out/tp4.cyacd` (needed for `toolkit fw restore`):

```sh
nu toolkit/mod.nu fw unpack PD-ID100_B009_US.bin
# or directly with hhkb-studio-re-flasher:
target/release/hhkb-studio-re-flasher sections PD-ID100_B009_US.bin
target/release/hhkb-studio-re-flasher unpack PD-ID100_B009_US.bin out/
target/release/hhkb-studio-re-flasher extract PD-ID100_B009_US.bin bt.bin --section BT
```

Load the toolkit as a Nushell overlay:

```nu
overlay use --prefix toolkit
toolkit
```

Or call it without an overlay:

```sh
nu toolkit/mod.nu fw status
nu toolkit/mod.nu fw plan prober
nu toolkit/mod.nu fw flash prober
nu toolkit/mod.nu fw probe info
nu toolkit/mod.nu fw probe dump 0x08000000 0x8400 --out pfu-bootloader.bin --timeout 30sec
nu toolkit/mod.nu fw probe boot
nu toolkit/mod.nu fw restore
```

The toolkit splits into three command groups:

- `toolkit fw ...` unpacks stock containers (`unpack`), builds and packs STM32 images (`build`), flashes through PFU's bootloader (`status`, `info`, `images`, `plan`, `flash`, `restore`), and talks to `hhkb-studio-re-prober`'s AT console (`probe`, `console`).
- `toolkit trace ...` turns raw DNG captures into flat-fielded, CLAHE-enhanced grayscale trace maps (`enhance`, `batch`, `tiff`, `clean`).
- `toolkit dump ...` runs the bootloader-entry, USB capture, and DFU backup commands (`status`, `bootloader`, `capture`, `backup`, `verify`).

See [../docs/firmware.md](../docs/firmware.md) for the firmware internals, failsafes, and AT command table.
