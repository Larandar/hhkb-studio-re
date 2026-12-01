# Reversible STM32 flashing under RDP 1

The STM32L433RCT6 inside the HHKB Studio ships locked at Readout Protection level 1, `OPTR` low byte `0xBB`. At first glance, that makes custom firmware look like a one-way trip: regress RDP 1 to 0, mass-erase the chip, and lose PFU's bootloader for good.

You do not need to touch RDP at all. PFU's HID bootloader flashes custom images straight into `0x08008400`, keeps itself intact, and lets you restore stock `MAIN` whenever you want.

## Why RDP 1 does not stop you

RDP level 1 blocks SWD probes and ST's ROM DFU (`0483:df11`) from reading or writing flash. It does not restrict code already executing from internal flash.

PFU's bootloader lives in `0x08000000..0x08008400`, so it can erase and program `0x08008400` upward while RDP 1 stays on. It checks transfers with 8-bit additive checksums rather than a cryptographic signature (see [firmup-protocol.md](firmup-protocol.md)), and a `FirmType.MCU` update never touches the bootloader region.

This is the same trick `l3tnun/hhkb_hybrid` uses on the HHKB Hybrid (`04fe:0021`), where custom QMK replaces the app over HID and leaves the stock bootloader and nRF52 alone. Only the idea carries over, not the bytes or addresses. Hybrid loads its app at `0x08010000` with `AA AA` framing and CRC-16. Studio loads its app at `0x08008400` with `F7`/`F6` framing and 8-bit additive checksums.

## What ran on hardware

I tested every step on the PD-ID100 rev A2 unit with `hhkb-studio-re-flasher` (`crates/hhkb-studio-re-flasher/`) and `hhkb-studio-re-prober` (`crates/hhkb-studio-re-prober/`):

1. **Bootloader entry.** Sending `0B 02` to the VIA interface on `04fe:0016` dropped the normal interfaces and brought up PFU's HID bootloader on `04fe:0015` (64-byte reports, descriptor `06 00 ff`). Power-cycling without flashing brought `04fe:0016` right back.
2. **Stock round-trip.** Flashing stock B0.09 `MAIN` (92,750 bytes, 1,657 packets) took about 7 seconds. The bootloader ACKed every packet, verified the full-image checksum `0x55` in `FirmupEnd`, and booted back into `04fe:0016` with all five interfaces working.
3. **Zeroed trailer bytes.** Flashing stock `MAIN` with the four unknown trailing bytes (`13 c7 de 35`) replaced by zeros still booted. Those four bytes do not gate startup.
4. **Custom firmware and return.** Flashing `hhkb-studio-re-prober.bin` (packed with a valid `UFD` suffix) booted at `0x08008400`, opened the USB CDC AT console on `1209:0001`, dumped PFU's bootloader (`0x08000000..0x08008400`, CRC-32 `181df4b9`), and jumped back to PFU's bootloader on `AT+BOOT`. Reflashing stock `MAIN` put the keyboard back to factory state.

## Staying safe in custom firmware

Because the running app is what hands control back to `04fe:0015`, any custom image needs reliable exits. `crates/hhkb-studio-re-board/` wires up four of them:

- **Command or key hold.** `AT+BOOT` in `hhkb-studio-re-prober`, or holding any key while plugging in USB on `hhkb-studio-re-rmk`, writes `0xAEDEAEDE` to `0x2000FFF8` and `0x0D15EA5E` to `0x2000FFFC` and fires `SYSRESETREQ`.
- **Independent watchdog.** `IWDG` starts before clock setup with an 8-second timeout. If the image hangs, the next boot sees `IWDGRSTF` and jumps straight to PFU's bootloader.
- **USB timeout.** If USB fails to enumerate within 20 seconds, the image enters PFU's bootloader.
- **Fault handlers.** Both Rust `panic` and Cortex-M `HardFault` write the two magic words and reset.

## Last-resort recovery with SW1

If a broken image crashes before the reset handler arms the watchdog, SW1 under the space bar still saves the board.

Holding SW1 for about 5 seconds boots ST's ROM DFU on `0483:df11`, which lives in immutable system memory. Under RDP 1, ROM DFU cannot read or program flash (RM0394), so recovery means issuing an RDP 1 to 0 regression over DFU. That mass-erases the entire 256 KiB flash, PFU's bootloader included. From there, ROM DFU can write back a bootloader dump and stock B0.09 `MAIN`. ST documents this flow, though I have not had to run it on this unit.

SW1 also means you can regress RDP 1 to 0 without soldering or clipping onto the backside SWD pads (`T15`/`T16`), as long as you have a verified bootloader dump saved first.
