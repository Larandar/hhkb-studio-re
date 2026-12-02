# Bluetooth host link (`USART2`)

This page specifies the wire protocol between the STM32L433RCT6 and the internal Nordic nRF52 on the HHKB Studio (`PD-ID100` rev A2). It comes from two disassemblies: stock B0.09 `MAIN` (`out/mcu-stock.bin`, addresses `0x08…`) and the stock nRF52 application (`out/bt.bin`, whose load address in `FirmupStart` is `0x00019000` with a `0x140`-byte prefix ahead of `0x19000` in the binary, so disassembly file offset 0 maps to `0x18ec0`).

Confidence tags follow [README.md](../README.md#confidence-tags) (`(read)`, `(likely)`, `(observed)`). Tests `BT-1..BT-7` are in [counter-test-protocol.md](counter-test-protocol.md); observations so far are [below](#observed-on-hardware-2026-12-01).

## Physical link

- `USART2` (`0x40004400`), `PA2` TX (STM32 → nRF52) / `PA3` RX (nRF52 → STM32), `AF7`.
- 115200 baud, 8N1, no flow control. The baud value `0x1c200` is stored at `0x0800ca04`. (read)
- `PB6` is an open-drain control line from the STM32 to the Bluetooth module (driven low early in stock boot, released at end of board init; see [stock-firmware.md](stock-firmware.md#pin-roles-found-in-the-board-code)). Custom firmware does not yet drive `PB6`. (read; role likely)

## Framing

The two directions use different sync bytes.

| Direction | Frame | Source |
| --- | --- | --- |
| STM32 → nRF52 | `FD, len, type, payload[len-1]` | (read) builders store `0xFD` at `0x20008a38`; nRF parser `0x1ee6c` syncs on `0xFD` |
| nRF52 → STM32 | `FA, len, type, payload[len-1]` | (read) nRF sender `0x1ebd4`; STM32 parser `0x080114ac` compares with `0xFA` at `0x080114cc` |

In both directions, `len = 1 + payload_len` and the frame is `len + 2` bytes on the wire. Frames carry no checksum.

Neither stock parser bounds `len` or times out between bytes. (read) A stray sync byte or a truncated frame desynchronizes the receiver until the bogus frame completes. So a sender must never abort a frame halfway through.

How the STM32 receiver behaves (read `0x080114ac`):

1. It stores each byte at `buf[count]`. If `buf[0] != 0xFA`, it clears the buffer, which drops non-sync bytes one at a time.
2. Once `count >= 3`, the frame is complete when `count >= buf[1] + 2`.
3. Any complete frame sets the ack flag `0x20004ed2`.
4. Type `0x04` frames are dispatched on `cmd`. Type `0x05` frames go to the VIA handler with 31 bytes. All other types are discarded.

## STM32 → nRF52 packet types

| `type` | `len` | Wire bytes | Payload | Source |
| --- | --- | --- | --- | --- |
| `0x01` keyboard | `0x09` | 11 | `[mods, 0x00, k0..k5]`; stock always writes byte 1 as `0` | (read) `0x08018544` |
| `0x02` mouse | `0x06` | 8 | `[buttons, b1, b2, b3, b4]` (dx, dy, wheel, pan assumed) | (read) `0x080169f4`; field names (likely) |
| `0x03` consumer | `0x03` | 5 | usage `u16` LE | (read) `0x08016aa4` |
| `0x04` command | `3 + n` | `5 + n` | `[cmd, sub, data[n]]` | (read) `0x08016938` |
| `0x05` raw / VIA | `0x21` | 35 | 32 bytes | (read) `0x0801699c` |
| `0x06` system | `0x03` | 5 | usage `u16` LE | (read) `0x08016a58` |

The HID types (`0x01`, `0x02`, `0x03`, `0x05`, `0x06`) are sent without waiting for an ack. Only type `0x04` goes through the command queue. (read)

## Commands, STM32 → nRF52 (`type 0x04`)

| `cmd`, `sub` | Data | Meaning | Reply | Source |
| --- | --- | --- | --- | --- |
| `03, 00` | none | Version query | `FA 06 04 03 c0 c1 c2 c3` | (read) nRF `0x1f07c` → `0x1ec04` |
| `04, 00` | none | Bluetooth address query | `FA 08 04 04 a0 a1 a2 a3 a4 a5` | (read) nRF `0x1f082` → `0x1ec38` |
| `06, 05` | none | Paired-slot mask query | `FA 04 04 06 05 mask` | (read) STM32 `0x0800ca3a`, nRF `0x1f5b4..0x1f62c` |
| `06, 06` | `u16` BE, centivolts | Battery voltage | none | (read) `0x0800df50..0x0800df86` |
| `00, {1,2,4,6,7}` | ? | Undecoded | ? | (read) sent; meaning open |
| `01, {0,2,4,5,6}` | ? | Undecoded. Sub `6` is sent when the battery is below 4.1 V, followed by a 350 ms wait | ? | (read) `0x0800dea4`; "low-battery notice" (likely) |
| `05, keycode & 0xFF` | ? | Undecoded; no ack wait | ? | (read) |

Reply payloads:

- **Version.** The four ASCII hex characters come right after `cmd`, with no sub byte. `out/bt.bin` sends `"0201"` (`sprintf "%04X"` of `0x0201`). (read) The STM32 copies them only while its stored version is all zero.
- **Address.** `a0..a5` is the nRF's `ble_gap_addr_t.addr`, least significant byte first (`sd_ble_gap_addr_get`, `svc 0x6D`). The conventional display is `a5:a4:a3:a2:a1:a0`, which is how stock prints it (`0x08011566`). This reply sets the stock "BT exists" flag `0x20004e10`. (read)
- **Paired mask.** `mask = (bonds | bonds >> 4) & 0x0F`, computed over 8 bond entries. Bit 0 is slot 1 and bit 3 is slot 4 (STM32 `0x0801198c`). (read)
- **Battery.** The STM32 converts the double at `0x200010c8` (in volts) to float, multiplies by `100.0f` (literal at `0x0800dfa0`), and sends the result as `u16` big-endian. 412 means 4.12 V. When flag `0x2000883b` is set it sends the constant `600` (6.00 V) instead. (read) That flag most likely means external (USB) power. (likely) The nRF compares the value against 460, 440, and 410 and maps it to 100%, 15%, 5%, and 0% (`0x1ee14`). (read) That this mapping feeds the BLE Battery Service (`0x1f538`) is (likely). The STM32 also sends a battery frame on its own whenever its battery bucket changes (`0x0800efdc`). (read)

## Commands, nRF52 → STM32 (`type 0x04`)

The STM32 dispatches on `cmd` (`tbb` at `0x08011526`). (read)

| `cmd` | Payload after `cmd` | Meaning | STM32 action |
| --- | --- | --- | --- |
| `02` | ? | Status | Prints "BT Status" only |
| `03` | `c0..c3` | Version reply | Stores the version if none is stored yet |
| `04` | `a0..a5` | Address reply | Sets the exists flag and stores the address |
| `05` | `sub` | Passcode: `0` = exit, `1` = enter | Sets `0x20004e15` |
| `06` | `sub, b2` | Link state, by `sub` (see below) | Updates link state / paired mask / battery |
| `07` | `d0, d1` | DUT (factory test) result | Forwards to USB |
| `08` | `rssi` (`i8`) | RSSI | Prints it |

`cmd 06` sub values. The nRF always sends three bytes `[06, sub, b2]`, but `b2` is valid only when `sub = 5`. For every other sub it is stale buffer content. (read `0x1ec74`)

| `sub` | Meaning |
| --- | --- |
| `0` | Fast advertising |
| `1` | Slow advertising |
| `2`, `3` | Connected |
| `4` | Disconnected |
| `5` | Paired mask in `b2` |
| `6` | Battery request: the STM32 answers with a battery frame (`0x0800df50`) |

The nRF also sends unsolicited frames:

- At its own boot, it sends the address reply, then the version reply after a conditional 300 ms delay, then a paired-mask frame. (read: `0x1f1f4`, `0x1f1fc`, `0x1f5b4`)
- It sends link-state frames and battery requests at any time.

The STM32 receiver must therefore drain RX continuously.

Type `0x05` from the nRF (`FA 21 05` + 32 bytes) is a raw/VIA report. The STM32 passes its 31 bytes after `buf+3` to the VIA handler `0x08015100`. (read) Custom RMK handling of inbound `0x05` frames is not implemented yet. (plan)

## Presence gating and ack timing

The stock send routine is `0x0800c968(cmd, sub, data, n)`. (read)

- Until the exists flag is set by an address reply, it drops every command except `cmd 3` and `cmd 4`.
- It clears the ack flag, queues the frame, then:
  - `cmd 5`: waits 3 ms and returns, with no ack wait.
  - any other command: waits 20 ms, then polls the ack flag up to 16 × 10 ms (180 ms worst case).
- A timeout is ignored. There is no retry.
- Any complete inbound frame counts as the ack. Stock does not match the reply to the command.

The stock boot presence check "Check BT Exist" (`0x0800c9f4`) sets 115200 baud, waits 1000 ms, then sends `cmd 3/0`, `cmd 4/0`, and `cmd 6/5`. (read)

## Observed on hardware (2026-12-01)

- **RX sync is `0xFA`.** Every reply seen from the module, in the RMK image and in the prober, starts with `FA`. (observed)
- **`cmd 3` is the version query.** `FD 03 04 03 00` was answered with `FA 06 04 03 30 32 30 31`, the text `0201`. (observed) The bench module therefore runs the same build as `out/bt.bin`.
- **`cmd 4` is the address query.** RMK received a complete 10-byte reply `FA 08 04 04` followed by six address bytes, and set its presence flag from it. (observed) The address itself is not recorded here.
- **`cmd 6/5`.** The reply begins `FA 04 04 06 05`; the mask byte was not captured. (observed)
- **The module is unresponsive for the first seconds.** After an STM32 reset, queries sent at 1.0 s, 1.2 s, and 2.4 s got no answer; the one at 3.6 s was answered within 1 ms. A version query sent at 1.0 s was therefore lost, and RMK does not repeat it. (observed)
- **The prober's receive path loses bytes.** `AT+BTSEND` reports noise and overrun errors and usually delivers two to four bytes of a longer reply. Both the prober (`crates/hhkb-studio-re-prober/src/btprobe.rs`) and RMK use 256-byte ring-buffered RX, but the prober opens and drops `USART2` per command instead of draining continuously. Treat a short reply from the prober as a tool fault, not as a module reply.

## Requirements for the custom firmware

1. Sync RX on `0xFA` only. Reject `len` values of `0` or above 64 and re-examine the rejected byte as a possible sync. Consume every frame whole, by its length, before judging its type. Accept only types `0x04` (payload at least 1 byte) and `0x05` (exactly 32 bytes), and drop other types silently.
2. Reset the parser after a 5 ms gap between bytes, and after any `USART` error. A 35-byte frame takes about 3 ms.
3. Receive through a circular-DMA ring buffer, drained by one task that is always running.
4. Never abort a frame while transmitting it.
5. Send only `cmd 4/0` (and optionally `cmd 3/0`) until an address reply has arrived. Retry `cmd 4/0` once a second until answered, up to ten times (the nRF's boot announcement also counts). Once `cmd 4/0` succeeds, send `cmd 3/0` (if version is still unset) and `cmd 6/5`. `crates/hhkb-studio-re-rmk/src/bt.rs` does this, and also treats any decoded frame as a sign of presence; that build has not run on hardware.
6. After a type `0x04` send, wait up to 200 ms for a matching `type 0x04` reply (`cmd` matching the request, ignoring unsolicited `cmd 06` link-state/battery-request frames and `type 0x05` frames). Do not wait after `cmd 5` or after HID types. `crates/hhkb-studio-re-rmk/src/bt.rs` matches the reply to its request (`Inbound::answers` in `crates/hhkb-studio-re-proto/src/bt.rs`).
7. Battery values are in centivolts. `600` means external power. (likely)

## Open questions

- What `cmd 0` (subs 1, 2, 4, 6, 7), `cmd 1` (subs 0, 2, 4, 5, 6), and `cmd 5` mean. The nRF dispatches `cmd 1` subs 0..6 to events 7, 5, `0xA`, 9, and `0xB` (`0x208bc`), and sends `cmd 5` data to `0x20110`.
- What payload `cmd 2` (status) carries.
- What flag `0x2000883b` means, and whether battery percent reaches the BLE Battery Service.
- How long the module stays unresponsive after a cold power-on rather than an STM32 reset.
