# HID firmware-update (firmup) protocol

This protocol comes from decompiling PFU's HHKB Studio Keymap Tool v1.1.2 (`HHKBStudioKeymapTool.exe`, a .NET/WPF app, sha256 `42c8a380...67dcb84`), then checking the wire behavior on hardware.

All of it lives in four classes: `Models/KeyboardDriver.cs`, `Models/USBDriver.cs`, `Models/FirmType.cs`, and `Models/ConstDefinition.cs`. PFU left the original Windows build paths in the binary (`D:\MochaGit\mocha-KeymapTool-Win\...`), which is where the internal name "Mocha" comes from.

## Targets and container format

Both `FirmType` and the public firmware container `PD-ID100_B009_US.bin` hold six sections in this order:

| Index | FirmType | Target | Load address | Packet size |
| --- | --- | --- | --- | --- |
| 0 | `MCU` | STM32L433 application | `0x08008400` | 56 bytes |
| 1 | `BT` | nRF52 application | `0x00019000` | 32 bytes |
| 2 | `TouchPad1` | Pad S-L, Side Left (`0x08`, pad ID `0x12`) | `0x08008400` | 56 bytes |
| 3 | `TouchPad2` | Pad F-L, Front Left (`0x09`, pad ID `0x22`) | `0x08008400` | 56 bytes |
| 4 | `TouchPad3` | Pad F-R, Front Right (`0x0a`, pad ID `0x32`, not yet read on hardware) | `0x08008400` | 56 bytes |
| 5 | `TouchPad4` | Pad S-R, Side Right (`0x0b`, pad ID `0x42`) | `0x08008400` | 56 bytes |

`FirmupStart` sends `08 00 84 00` for every non-BT target, including the four touchpads. The BT address `00 01 90 00` (`0x00019000`) matches the nRF52 vector table base in the public B0.09 image.

The container (`GetFirmDataSize`, `GetFirmPosition`, `GetFirmData`) is six sequential records. Each record has a 16-byte header followed by a payload padded up to a 16-byte boundary. Header offset `+12` stores the payload length as a big-endian `uint32` (`ConvertBytesToInt` reverses four bytes before reading little-endian). Record `N` starts right after record `N - 1`'s padded payload.

## USB HID transport

- **No Report ID.** Every report on the wire is `[0x00][payload]`. `USBDriver.Send` always sets `Report[0] = 0`, the standard HID convention when no Report ID exists.
- **Dynamic report lengths.** `USBDriver.OpenHidDevice` reads report length from the interface via `HidP_GetCaps` and falls back to `BufferSizeUSB + 1 = 33` only when preparsed data fails.
- **Channel labels stay off the wire.** The strings `"0xE0"` through `"0xE5"` in the vendor code, written `rpt E0..E5` below, are internal labels. `Receive` only checks `id.Contains("E")` to pick a reply buffer size; those bytes never hit USB.
- **Application interface on `04fe:0016`.** Normal VIA vendor HID on usage page `0xFF60`. Payload is 32 bytes, 33 bytes on the wire with the leading `0x00`, confirmed by reading the live HID report descriptor (`Report Count 0x20, Report Size 8`, no Report ID item).
- **Bootloader interface on `04fe:0015`.** Sending `0B 02` on the VIA interface drops every normal interface and brings up one vendor HID interface on usage page `0xFF00`, descriptor prefix `06 00 ff`, with 64-byte IN and OUT payloads (65 bytes on the wire). Power-cycling without flashing brings the keyboard back to `04fe:0016`.
- **Frame headers.** Host requests start with `0xF7` and device replies start with `0xF6`. Payload bytes 1 and 2 are the command byte and its bitwise NOT (`0x31`/`0xCE`, `0x33`/`0xCC`, `0x34`/`0xCB`, `0x61`/`0x9E`, `0x63`/`0x9C`, `0x01`/`0xFE`). Byte 3 is `FirmType`.
- **Different dialect from HHKB Hybrid.** `06 00 ff` with 64-byte reports matches the HHKB Hybrid bootloader interface family, but the command bytes do not. Hybrid (`l3tnun/hhkb_hybrid`) uses `AA AA`/`55 55` framing, reflected CRC-16-CCITT, and 57-byte chunks. Studio uses `F7`/`F6` framing, 8-bit additive checksums, and 56-byte chunks (32 bytes for BT).

## Command set

All bytes below are report payloads without the leading `0x00`. `rpt E*` is the vendor tool's internal channel label.

```text
FirmupEnterTouchPad        rpt E0   03 11 05 03 <i> 00 07 01 07     (i = 0..3; wakes all four pads)
FirmupModeChange           rpt E0   0B 02                           (enters PFU HID bootloader 04fe:0015)

GetMCUBootloaderVersion    rpt E2   F7 01 FE 00 02                  -> F6 02 FD 00 02 ...
GetBTVersion               rpt E2   F7 01 FE 01 02                  -> F6 02 FD 01 02 ...
FirmupGetVersion(t)        rpt E5   F7 01 FE <t> 02                 -> F6 02 FD <t> 02 00 01
FirmupForBTAndTouchPad(t)  rpt E0   F7 61 9E <t>

FirmupStart(size, t)       rpt E1   F7 31 CE <t> <A0 A1 A2 A3> <S_hi S_mid S_lo>
                                    A = load address (32-bit BE; MCU/pads 08 00 84 00, BT 00 01 90 00)
                                    S = payload size (24-bit BE)
                                    -> F6 41 BE <t> <A..> <S..>

FirmupSend(...)            rpt E2   F7 33 CC <t> <P_hi P_mid P_lo> <cksum> <data...>
                                    P = byte offset of packet (24-bit BE)
                                    data = 56 bytes (MCU/pads) or 32 bytes (BT); final packet may be short
                                    cksum = 8-bit sum of data bytes in this packet
                                    -> F6 42 BD <t> <R_hi R_mid R_lo> <cksum>
                                    R = cumulative received byte count

FirmupEnd(...)             rpt E4   F7 34 CB <t> <cksum>            (MCU and pads)
                           rpt E3   F7 34 CB <t> <cksum>            (BT)
                                    cksum = 8-bit sum over the entire image
                                    -> F6 44 BB <t> [<cksum>]

ExitFirmup(t)              rpt E*   F7 63 9C <t> ...
```

`0B 02` enters PFU's HID bootloader on `04fe:0015`. Do not confuse it with `0B 01`, which jumps through the stock application into ST's ROM DFU on `0483:df11`.

## Update sequence

`Firmup` handles two starting states. If the app responds, `RunningFirmware` is `AppFirmware` and updates run in normal order. If only the bootloader responds, such as after a cut-off flash, `RunningFirmware` is `BootFirmware` and the tool writes the MCU first to recover the board.

Normal `AppFirmware` order:

1. `CheckSameKeyboard`, then `FirmupEnterTouchPad` for `i = 0..3` to wake all four gesture pads.
2. `FirmupModeChange` (`0B 02`). The keyboard re-enumerates on `04fe:0015` and the host reconnects with `FirmWareConnect`.
3. Touchpads `FirmType` 2 to 5, one by one: `FirmupGetVersion` -> `FirmupForBTAndTouchPad` -> `FirmupStart` -> `FirmupSend` (56-byte packets) -> `FirmupEnd` -> `ExitFirmup`.
4. `GetBTVersion` to verify the BT MAC, `ExitFirmup(MCU)`, then reconnect.
5. Bluetooth (`FirmType` 1): `FirmupForBTAndTouchPad(BT)` -> `FirmupStart` -> `FirmupSend` (32-byte packets) -> `FirmupEnd` (`rpt E3`) -> `ExitFirmup(BT)`.
6. Main MCU (`FirmType` 0): `WriteMCUFirmWare` runs `FirmupStart` -> `FirmupSend` (56-byte packets) -> `FirmupEnd`, then reconnects.

The STM32 proxies all updates. Neither the nRF52 nor the four Cypress touchpads have a USB connection; the STM32 takes their firmup frames over USB HID and forwards them on the internal buses. If you run custom STM32 firmware without that relay, PFU's Keymap Tool cannot update the pads or Bluetooth. Reflash stock `MAIN` first, run the vendor update, then flash your custom image back.

## Minor open points

- Exact trailing bytes of `ExitFirmup` after `F7 63 9C <t>`.
- Whether PFU's bootloader reads or ignores the `FirmupStart` load address for touchpads and BT, since all four pads pass the MCU address `08 00 84 00`.
