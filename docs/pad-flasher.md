# Front Left pad flasher

How the prober and toolkit reprogram **one** pad, Front Left (`F-L`, 7-bit `0x09`, `INT` `PB3`, stock image `out/tp2.cyacd`, pad ID `0x22`), through its Cypress I2C bootloader. Only Front Left may be flashed with custom pad firmware; no other pad is ever sent a bootloader packet. The firmware that goes onto the pad is specified in [cy8c4014-custom-fw.md](cy8c4014-custom-fw.md), and the register map and bus behavior in [touchpad-protocol.md](touchpad-protocol.md).

Confidence tags follow [README.md](../README.md#confidence-tags) (`(observed)`, `(read)`, `(vendor)`, `(likely)`, `(plan)`, `(open)`). STM32 addresses refer to PFU's bootloader (`0x08000000..0x08005FFF`) from the 2026-12-01 flash backup; pad addresses refer to `tp2`. No bytes of PFU's bootloader appear in the repo.

Vendor documents cited: Bootloader and Bootloadable component datasheet 002-09794 Rev *A (v1.50; same content family as 001-92648 Rev *A, cited in [touchpad-protocol.md](touchpad-protocol.md)), sections "Bootloader Packet Structure", "Status/Error Codes", "Bootloader Commands", "Metadata Memory Map", pp.9, 18-19, 29, 48-54; Cypress host library header `cybtldr_command.h` (constants).

**Hardware status:** Steps 0 to 2 have run on Front Left (see [Section 7](#7-observed-on-hardware-2026-12-01)). Steps 3 to 6 are currently **blocked** because every `Enter` after the first returned status `0x04`; do not run Steps 3 to 6 until the `0x00` leading-write hypothesis in Section 7 is resolved.

## 1. Protocol as established

- **F1. Host side.** PFU updates pads with the Cypress "cybtldr" v1 host library compiled into its STM32 bootloader. (read) Packet builders: Enter `0x08001184` (cmd `0x38`), Exit `0x080011B4` (`0x3B`), Get Flash Size `0x080011E6` (`0x32`), Program Row `0x08001218` (`0x39`), Send Data `0x08001278` (`0x37`), Verify Row `0x080012CC` (`0x3A`); checksum `0x08001120`; result parsers `0x080013A8`, `0x080013DE`, `0x08001436`, `0x08001552`; StartBootloadOperation `0x08001670`; ProgramRow `0x08001590`; VerifyRow `0x080017FA`; ValidateRow (Get Flash Size cache) `0x0800174A`; EndBootloadOperation `0x08001308`; whole-image loop `0x08000DE0` (header line, checksum type, Enter, per row parse + ProgramRow + VerifyRow, Exit). Comm struct in RAM at `0x20000250` = {ReadData `0x08003851`, WriteData `0x08005959`, MaxTransferSize 64}.
- **F2. Address in bootloader mode.** The bootloader answers on the pad's own application address. (read from host side; observed on Front Left, Section 7) The STM32 sets the target address once per HID report from the table at `0x08005B86` indexed by FirmType (8-bit `0x10, 0x12, 0x14, 0x16` for FirmType 2..5, i.e. 7-bit `0x08` S-L, `0x09` F-L, `0x0a` F-R, `0x0b` S-R; code `0x08000526`) and uses it for the `0xAA` entry write and every bootloader packet. Front Left answers on `0x09` in both modes.
- **F3. Wire transactions.** (read) WriteData is one I2C write of the raw packet (START, addr+W, bytes, STOP) followed by `HAL_Delay(16 ms)`. ReadData is an I2C write of one byte `0x00`, repeated START, read N bytes, STOP, then `HAL_Delay(1 ms)`. Why the `0x00` byte is harmless in PFU's sequence is not established (open), and Section 7 suspects it causes status `0x04` on repeated `Enter`. The STM32 read helper waits for RXNE with no timeout (it never abandons a transfer); the write helper gives up after 15,000 TXIS polls and re-inits I2C1.
- **F4. Entry sequence used by PFU.** (read) (a) at every STM32-bootloader start, for pads 0..3: a 9-byte write from register `0x00` with reg `0x07 = 7` (keep scanning), 150 ms after each (`0x08003A2E`, called from `0x08005A70`); (b) the entry write, a 6-byte write from register offset `0x00` whose sixth byte (reg `0x04`) is `0xAA`, then 10 ms (`0x08003A0A`); (c) 120 ms; (d) Enter Bootloader sent as 8 bytes (the 7-byte packet plus one trailing buffer byte), no read (`0x0800395A`); (e) 120 ms; (f) Get Metadata (`0x3C`, data byte `0x00`), write, 5 ms, read 56 bytes (`0x080039B2`); these bytes are the FirmupGetVersion answer (`0x08000778`). The FirmupForBTAndTouchPad handler (`0x08000888`) repeats the `0xAA` entry write on a pad already in bootloader mode, and the later program loop starts with a normal 7-byte Enter and a 15-byte read. So Enter can be repeated, and a non-SOP write to a bootloader-mode pad is tolerated in PFU's sequence.
- **F5. How long the bootloader stays.** (vendor; likely applies) Entered through the application's `Bootloadable_Load` (`0x40` at `0x20000064`, then software reset), the bootloader waits for commands forever ("Set Wait Time (Forever)"). With an invalid application it also stays forever. It leaves only on Exit (`0x3B`) or reset. Whether PFU enabled the power-up "Wait for command" window (component default 2 s) is not known. (open)
- **F6. Framing.** (vendor + read) Host packet = `0x01` | cmd | len16 LE | data | checksum16 LE | `0x17`. Response = `0x01` | status | len16 LE | data | checksum16 LE | `0x17`. All multi-byte fields are LSB first. The checksum type is the sixth byte of the `.cyacd` header: `0x00` for all four stock images = basic summation, the 16-bit sum of every byte from SOP through data, two's complement. PFU picks sum or CRC-16 from that byte (`0x08001664`, `0x08001120`). PFU does not check response checksums (read); this tool does.
- **F7. Status codes.** (vendor) `0x00` success, `0x01` key, `0x02` verify, `0x03` length, `0x04` data, `0x05` command, `0x06` device, `0x07` version, `0x08` checksum, `0x09` array, `0x0A` row, `0x0B` protect, `0x0C` app, `0x0D` active, `0x0E` callback, `0x0F` unknown.
- **F8. Packet size.** (read) MaxTransferSize is 64 bytes per packet. With the cybtldr split rule (TRANSFER_HEADER 11) a 64-byte row goes as Send Data carrying 53 bytes (packet 60 B), then Program Row with array 0, row LE and the last 11 bytes (packet 21 B, length field `0x000E`). Reply lengths PFU reads: Enter 15, Get Flash Size 11, Send Data 7, Program Row 7, Verify Row 8, Get Metadata 56 (truncated; the full reply is 63). Exit has no read.
- **F9. Verify Row.** (read + vendor) The device returns a 1-byte checksum of the 64 flash bytes, `(0 - sum8(data)) & 0xFF`. PFU compares it with `(cyacd_row_checksum + array + row_lo + row_hi + size_lo + size_hi) & 0xFF`, which is the same value. Checked on `tp2`: row 74 gives `0x27`, row 251 `0x27`, row 255 `0x86`.
- **F10. Enter reply.** (read + vendor) Data is 8 bytes: silicon ID (4, LE; `9A 11 48 0A` for `0x0A48119A`), silicon revision (1, `0x00`), bootloader version (3). PFU refuses unless ID and revision equal the `.cyacd` header and version byte index 2 is `0x01` (`0x08001670..0x0800171E`).
- **F11. Application validation.** (vendor; likely applies to PFU's bootloader, because protocol, commands and metadata layout match the component exactly) The classic single-app bootloader validates the application at startup (8-bit sum over `(last_bl_row+1)*64` for application length, metadata row excluded, compared with metadata byte `0x00`). Valid: it runs the application. Invalid: it stays in the bootloader. Exit (`0x3B`) also validates before the reset and falls back to the bootloader if invalid. "Fast bootloadable application validation" may be enabled (unknown); it computes once and sets metadata `0x11`, and then the metadata row is erased when an update starts. Consequence: an image with a wrong application checksum is recoverable (the pad stays in the bootloader). An image with a correct checksum that never services I2C is recoverable only by its own escape hatches or by a power-up wait window (open). This is the one way Front Left can be lost.
- **F12. Metadata row 255.** (vendor field names, stock values read) `0x00` application checksum (two's complement 8-bit sum of the application rows, metadata excluded); `0x01..0x04` start routine address, u32 LE ("Reset()"; the bootloader jumps there with its own stack, stock `0x1351` for `tp1` and `0x134D` for `tp2..4`, a stub that sets SP; for our crate the `Reset` symbol, which sets SP first, is the vector-table reset entry); `0x05..0x06` last bootloader row = 73 (`0x07..0x08` reserved 0); `0x09..0x0C` application length, u32 LE, `64 * app rows` (`tp2`: `0x2C80`); `0x0D..0x0F` 0; `0x10` active application 0; `0x11` verification status 0; `0x12..0x13` bootloader version `0x0001` (keep); `0x14..0x15` application ID 0; `0x16..0x17` bootloadable application version (stock `tp2` `0x2200`: `0x16` minor `0x00`, `0x17` pad ID `0x22`, mirrored to regs `0x05..0x06`); `0x18..0x1B` custom ID 0; `0x1C..0x3F` 0. Whether the bootloader checks anything beyond checksum, entry, length and last row is unknown (open); every stock convention is copied.
- **F13. Rows 0..73** are never sent. Whether the bootloader itself refuses Program Row for rows `<= 73` is unknown (open); the tool's gates refuse them.
- **F14. Hazards in bootloader mode.** (vendor + likely) The bootloader runs its command loop awake, so the application's sleep and clock-stretch-until-wake hazard does not apply. On PSoC 4000 every flash row write retunes the IMO/HFCLK and "can result in a NAK response when transactions occur during a row write. The bootloader host should be designed to retry" (vendor, p.4). The tool retries on **address** NACK only, because nothing was transferred. It never abandons a stretched clock.
- **F15. Application-mode hazard.** (read) Any bootloader packet written to a pad still running the stock application is an EZI2C register write starting at offset `0x01` (the SOP byte is taken as the offset). Verify Row writes its checksum low byte into reg `0x07`, which can be `6`, the no-wake trap. Send Data writes image bytes into regs `0x04..0x1F` (`0xAA` entry, `6` or `4` into reg `0x07`, reg `0x08` retune). The 7-byte Enter packet writes only regs `0x01..0x06` (scale `0x0038`, direction 0, reg `0x04` = `0xC7`) and is benign; reg `0x07` is untouched. So every packet except Enter requires a confirmed Enter reply from the same pad in the same session. This applies to read-only bootloader commands too.

## 2. Packets and vectors

Constants (Rust: `crates/hhkb-studio-re-proto/src/padboot.rs`; Nushell: `toolkit/cli/fw/pad.nu`): SOP `0x01`, EOP `0x17`, base packet 7 bytes, max packet 64, row 64 bytes, Send Data chunk 53, Program Row tail 11, array 0, first app row 74 (`0x4A`), metadata row 255, silicon ID `0x0A48119A` rev `0x00`, bootloader version byte 2 `0x01`. (read; vendor)

Commands built: Verify Checksum `0x31` (no data), Get Flash Size `0x32` (`[0x00]`), Send Data `0x37`, Enter `0x38` (no data), Program Row `0x39` (`[0x00, row_lo, row_hi, 11 bytes]`), Verify Row `0x3A` (`[0x00, row_lo, row_hi]`), Exit `0x3B` (`[0x00]`, PFU's 8 bytes), Get Metadata `0x3C` (`[0x00]`). Never built anywhere: `0x33`, `0x34` Erase Row, `0x35` Sync (needed if mid-row recovery without re-Enter is required), `0x36` Set Active App. (plan)

Reply lengths (7 + data): Enter 15 (data 8), Get Flash Size 11 (data 4: first u16 LE, last u16 LE), Send Data 7, Program Row 7, Verify Row 8 (data 1), Verify Checksum 8 (data 1, non-zero = valid), Get Metadata 63 (data 56). Exit: no read. (read; vendor)

Entry write: `00 00 40 00 02 AA` (sum `0xEC`), a write from offset 0 with regs 0..3 at their stock defaults and reg 4 = `0xAA`, the same shape as PFU's 6-byte write. (read; plan) Edge case: the stock pad only triggers phase-4 register actions when the 8-bit sum of `0x00..0x0F` changes ([touchpad-protocol.md](touchpad-protocol.md)), so if `0x00..0x04` already summed to `0xEC` mod 256 this write would be ignored. Timing: write settle 16 ms, read settle 1 ms (F3); wait after entry 1000 ms (PFU uses 130 ms with pads forced awake; ours is longer because the pad may be asleep, plan); address-NACK retries 5, 10 ms apart; stretch limit 1000 ms per clock; INT-hold 1000..10,000 ms, default 10,000 ms in `pad.nu`. (plan)

Test vectors (the Rust tests and `pad.nu selftest` must both match them byte for byte):

| Packet | Bytes |
| --- | --- |
| enter | `01 38 00 00 C7 FF 17` |
| exit | `01 3B 01 00 00 C3 FF 17` |
| size | `01 32 01 00 00 CC FF 17` |
| csum | `01 31 00 00 CE FF 17` |
| meta | `01 3C 01 00 00 C2 FF 17` |
| verify row 74 | `01 3A 03 00 00 4A 00 78 FF 17` |
| verify row 255 | `01 3A 03 00 00 FF 00 C3 FE 17` |
| error reply, status `0x0A` | `01 0A 00 00 F5 FF 17` |
| `tp2` row 74 program row | `01 39 0E 00 00 4A 00 48 07 21 01 60 FF 21 25 31 81 60 46 FC 17`; its Send Data packet is 60 B ending `E2 F2 17`; verify checksum `0x27` |
| `tp2` row 251 program row | `01 39 0E 00 00 FB 00` + 11 x `00` + `BD FE 17`; verify checksum `0x27` |
| `tp2` row 255 program row | `01 39 0E 00 00 FF 00` + 11 x `00` + `B9 FE 17`; verify checksum `0x86` |

`out/tp2.cyacd` sha256 `71f1f4a5f24b4659cc10d82287989fd2d8e97ffe7646e2dfcbccf334710fddfe`: 178 application rows (74..251) plus row 255; metadata checksum `0x02`, entry `0x134D`, length `0x2C80`, pad ID `0x22`. (read)

## 3. Safety gates

How firmware knows it is Front Left (plan):

1. The address must be the constant `0x09`.
2. The bootloader entry is written only after the pad at `0x09` reports reg `0x06 == 0x22` (its own image says Front Left). This read also proves it is in application mode.
3. Every packet other than Enter needs a valid Enter reply (SOP, length, EOP, checksum, silicon `0x0A48119A` rev `0`) from `0x09` since the last entry in this prober boot (F15). A resumed Enter that draws a well-framed reply with an error status keeps an earlier confirmation and opens Exit, so a pad that refuses Enter can still be sent back to its application. It also opens Get Flash Size, and a reply of rows `0x004A..0x00FF` then confirms the session: that confirmation rests on the address and the flash layout, not on the silicon ID, and exists because the bootloader has refused every Enter after its first (Section 7). An Enter reply with the wrong identity opens Exit only. (plan; untested) A resumed Enter with no reply or a misframed one closes the gate.
4. Send Data and Program Row only for rows 74..255, array 0. Verify Row accepts 0..255 (read-only).
5. Erase, Sync, Set Active App and the application-status commands are never encoded.

Because the bootloader keeps the per-pad address (F2, observed on Front Left), no other pad can be put in bootloader mode through this tool, and no other address is ever sent a bootloader packet. Other pads are not probed at all: addressing a sleeping pad and abandoning the transfer can hold `SCL` low until power is removed ([touchpad-protocol.md](touchpad-protocol.md)), so probing is itself a jam risk. The bus layer (`PadBus`) never abandons a stretched clock before 1000 ms, and on timeout releases both lines. (plan)

The Row buffer is cleared after every Program Row attempt, and the prober holds no state across a reboot; after a reset `--resume` re-runs Enter, which re-opens the gate on a valid reply, or on a refused Enter followed by a matching Get Flash Size (rule 3).

Residual risks:

- F2 and `tp2 <-> 0x09` are now observed on Front Left ([Section 7](#7-observed-on-hardware-2026-12-01)).
- A custom image that is checksum-valid but dead (Section 6, unrecoverable cases).
- Whether the bootloader refuses writes to rows `<= 73` is unknown (F13); our gates are the only protection, and they are tested on the host.
- The prober trusts one Enter reply until Exit or its own reset. If Front Left left its bootloader without our Exit (an unexpected reset, a brown-out, a bootloader timeout we do not know of), later packets would reach the stock application as register writes starting at offset 1, and some row checksums land on reg `0x07` as the dangerous values `0x04` or `0x06`. `pad verify` and `pad flash` therefore send Verify Checksum before each pass and stop if the reply is not a valid bootloader reply; a second Enter is not used for this because of the `0x04` re-Enter failure in Section 7. Verify Checksum (`01 31 00 00 CE FF 17`) is 7 bytes like Enter, so on the stock application it writes regs `0x01..0x06` only (read from the packet bytes; untested); Get Flash Size is 8 bytes and would put `0x17` in reg `0x07`. Whether Verify Checksum is answered after the first Enter has not been run. (open) A reset in the middle of a pass is not covered. Only Front Left is exposed. (plan)
- A fresh Enter that reaches the stock application instead writes regs `0x01..0x06` (scale becomes `0x0038`, direction base `0`, reg `0x04 = 0xC7`); none of these is a dangerous value and a pad reset restores them. (read from the packet bytes; untested)

## 4. Console commands (prober)

All bus commands use `PadBus` on PB9 (SDA) and PB8 (SCL) and need an I2C lease long enough for their operation (`+LEASE: need_ms=.. have_ms=..` on a short lease, see [i2c-lease.md](i2c-lease.md)). Addresses are hex, delays decimal ms. Address NACK on any transfer retries the same transfer up to 5 times, 10 ms apart; data NACK and a stuck `SCL` are never retried. Output lines can exceed 160 bytes. Hex in output is lowercase. `ERROR` is used for refusals and bus failures only; every judged bootloader reply prints a `+PADBL` line with `result=` and the command ends `OK`. `result` is one of `ok`, `status`, `noreply` (every byte `0xFF`), `framing`, `checksum`, `mismatch`, `wrongsilicon`. (plan)

| Command | Lease | Does | Line |
| --- | --- | --- | --- |
| `AT+PADID=<addr>` | 1500 ms | Read regs `0x00..0x1F` of any pad `08..0b` (write `0x00`, read 32). Read-only, application mode only | `+PADID: addr=0x09 regs=<64 hex>` |
| `AT+PADBLENTER=<addr>[,resume]` | 4000 ms | Addr must be `09`. Without `resume`: read reg `0x06`, require `0x22`, write the entry write, wait 1000 ms. Then (both forms): write Enter, 16 ms, read 15, decode. Clears the row buffer | `+PADBL: op=id addr=0x09 padid=0x22`, `+PADBL: op=entry addr=0x09`, `+PADBL: op=enter addr=0x09 status=0x00 silicon=0x0a48119a rev=0x00 blver=<6 hex, wire order> result=ok raw=<30 hex>`; decode error: `status=none result=<noreply\|framing\|checksum> raw=<hex>`; non-zero status: `status=0x05 result=status`; ID mismatch: fields printed, `result=wrongsilicon`, gate stays closed |
| `AT+PADBLDATA=<off>,<hex>` | none | Stage 1..32 bytes at hex offset `00..3f` of the 64-byte row buffer. No bus | `+PADBLDATA: off=0x00 n=32 loaded=<count>`; error text `usage: AT+PADBLDATA=<off>,<hex>  (off 00..3f, up to 32 bytes)` |
| `AT+PADBLPROG=<addr>,<row>,<cks>` | 2000 ms | Row `4a..ff`; `cks` = 8-bit row checksum of the 64 staged bytes. Checks before the bus, in order: address, gate (Send Data, Program Row), all 64 bytes staged (`row buffer incomplete (AT+PADBLDATA)`), checksum equal (`row data checksum mismatch`). Then Send Data, Program Row, Verify Row, one line each. Buffer cleared afterwards whatever happens | `+PADBL: op=send addr=0x09 row=0x004a status=0x00 result=ok raw=<14 hex>`, `op=prog` likewise, `+PADBL: op=verify addr=0x09 row=0x004a status=0x00 cks=0x27 want=0x27 result=ok raw=<16 hex>` (`result=mismatch` when different); bus loss gives `ERROR` with the bus message |
| `AT+PADBLVERIFY=<addr>,<row>` | 1500 ms | Verify Row, row `00..ff`, read-only | `+PADBL: op=verify addr=0x09 row=0x00ff status=0x00 cks=0x86 result=ok raw=<16 hex>` |
| `AT+PADBLSIZE=<addr>` | 1500 ms | Get Flash Size | `+PADBL: op=size addr=0x09 status=0x00 first=0x0049 last=0x00ff result=ok raw=<22 hex>` |
| `AT+PADBLCSUM=<addr>` | 1500 ms | Verify Checksum | `+PADBL: op=csum addr=0x09 status=0x00 valid=0x01 result=ok raw=<16 hex>`; status `0x05` means the command is not compiled in (`result=status`) |
| `AT+PADBLMETA=<addr>` | 1500 ms | Get Metadata | `+PADBL: op=meta addr=0x09 status=0x00 result=ok data=<112 hex>` |
| `AT+PADBLEXIT=<addr>` | 1500 ms | Write Exit, 16 ms, close the gate (also if the write fails) | `+PADBL: op=exit addr=0x09 result=ok` |
| `AT+PADINTHOLD=<addr>,<ms>` | none | Addr `09`, ms 1000..10000. Drives PB3 (Front Left `INT`) open-drain low for `ms`, then releases it. No I2C. This is the second escape hatch of the minimal image | `OK` only (emits no `+PADINTHOLD:` line in current `padboot.rs`) |

Refusal texts: `addr must be 09 (Front Left only)`, `pad id is not 0x22 (Front Left)`, `not in bootloader session (AT+PADBLENTER first)`, `row must be 4a..ff`, `wrong silicon id`, `command not allowed`. The gate and the packet layer are host-tested in `hhkb-studio-re-proto`; only Steps 0 to 2 have run on hardware.

## 5. Toolkit verbs

Invoked as `nu toolkit/cli/fw/pad.nu <verb>`; a `toolkit fw pad` wrapper is not wired yet. Hardware verbs take a lease at the start (`600000` ms for `enter`/`verify`/`flash`/`restore`, `10000` ms for `id`, `30000` ms for `exit`), drop it at the end (`i2clease 0`, also on error), wait up to 2 s for a reply (`enter` and the verify commands 4 s, a row write 6 s; each call returns as soon as the device answers), and stop with the message on any `ERROR` or on a missing `+PADBL` line.

| Verb | Hardware | Does |
| --- | --- | --- |
| `selftest` | no | Asserts the section 2 vectors; rebuilds row 255 of `out/tp1..tp4.cyacd` with `cyacd build-metadata` and compares with the stock rows; asserts the `tp2` verify checksums and the sha256 of `out/tp2.cyacd`. PASS/FAIL per check, errors on any FAIL |
| `plan <cyacd>` | no | Validates the file and prints the session packets, and for each row the verify checksum, the `AT+PADBLDATA`/`AT+PADBLPROG` lines and the three I2C packets (60, 21, 10 bytes); summary rows, bytes, estimated time (2 s per row, an estimate: no row has been flashed yet) |
| `pack-minimal [--out target/padfw/tp2-minimal.cyacd]` | no | Builds `crates/hhkb-studio-re-tp` with `--release --target thumbv6m-none-eabi --no-default-features --features f-l,minimal`, packs it with `cyacd pack-elf ... --pad-id 0x22 --app-minor 0xE1` (version `0x22E1`) and validates. Never writes under `out/` |
| `id [addr=09]` | read | `AT+PADID`; decodes regs `0x05..0x0F` and classifies `stock` (`0x0C..0x0F` all 0), `custom-minimal` (`43 59 01 xx`) or `other` |
| `enter --confirm front-left [--resume]` | write | `AT+PADBLENTER=09[,resume]`, requires `op=enter result=ok` (with `--resume`, `result=status` is also accepted), then `AT+PADBLSIZE=09`, which after a refused Enter must report rows `0x004a..0x00ff`; prints identity and size |
| `verify <cyacd>` | read | Needs a session. Sends `AT+PADBLCSUM=09` to reconfirm the session (success or status `0x05` counts; any other status stops the pass), then `AT+PADBLVERIFY` for every row in file order against the file's verify checksum; table of row, want, got, ok, note; row 255 with `got = want - 1` (two's-complement checksum drops by 1 when byte `0x11` changes from `0` to `1`) is reported as "meta differs by +1 (verification-status byte set?)" and fails standalone `verify`; then `AT+PADBLCSUM=09` and `AT+PADBLMETA=09` (the 56 bytes against row 255 bytes 0..55, differing offsets listed). Lease renewed every 25 rows. `pad plan` prints the estimated time |
| `flash <cyacd> --confirm front-left` | write | Checks: image valid, header `0A48119A0000`, metadata pad ID `0x22`, first row 74, metadata checksum ok, entry odd and inside the image. Sends `AT+PADBLCSUM=09` (reconfirm) and `AT+PADBLSIZE` first (rows must be `<= last`). Per row in file order (255 last): two `PADBLDATA` (offsets `00` and `20`) and `PADBLPROG` (the host waits up to 6 s for the write, above the device's `T_op = 2000 ms`, because `PadBus` has no overall bound on a stretched row write). Stops at the first failure and prints the row, the line, and the recovery text. After the last row requires `PADBLCSUM` valid non-zero (status `0x05`: warn, continue), then runs `verify` (`flash-run` in `pad.nu` tolerates the `+1` Fast Validation mismatch at offset `0x11`). Never sends Exit. `pad plan` prints the estimated time |
| `restore --confirm front-left` | write | `flash out/tp2.cyacd` after checking its sha256 |
| `exit --confirm front-left` | write | `AT+PADBLEXIT=09`, wait 2 s, `id 09` (rest a finger on Front Left first) |
| `inthold [--ms 10000]` | pin only | `AT+PADINTHOLD=09,<ms>` |

Implemented `cyacd.nu` behavior relied on by these verbs: `parse` returns the rows in file order with per-row verify checksums and a fuller metadata record, rejects checksum types other than `0`; `build-metadata` writes the F12 layout; `pack-bin` and `pack-elf` require an explicit `--pad-id` (`0x12`, `0x22`, `0x32`, or `0x42`), take `--app-minor` (default `0x00`), default the entry to the reset vector word at image offset 4, and refuse an image whose word 0 is not `0x20000800`.

## 6. First-use procedure

Do the steps in order and stop at the first surprise. In the steps below, `pad <verb>` is shorthand for `nu toolkit/cli/fw/pad.nu <verb>` (or define `alias pad = nu toolkit/cli/fw/pad.nu`).

Rules that hold throughout: never Exit and never power-cycle with a partially flashed image (the pad stays in its bootloader as long as it is powered, F5); if a row fails, rerun `pad flash`, do not exit. Rows 0..73 are never written, so the bootloader itself cannot be damaged by this tool (F13: the gates refuse them; whether the bootloader would also refuse is open).

### Step 0. Host-only checks

Run `nu toolkit/cli/fw/pad.nu selftest`, `plan out/tp2.cyacd`, then `pack-minimal` and `plan target/padfw/tp2-minimal.cyacd`. The owner flashes the prober image carrying the `PAD*` commands. Batteries out, USB within reach.

- Expect: all selftest checks PASS; plan lists 179 rows.
- A FAIL means the host encoding differs from the vectors: do not go on.
- Recovery: none needed, nothing touched hardware.

### Step 1. Read-only identity of Front Left

Rest a finger on Front Left so it is awake, then `pad id`. Optionally `AT+WATCH=PB3` shows `INT` on touch. Sent: `AT+I2CLEASE`, `AT+PADID=09` (one write of `0x00`, one 32-byte read).

- Expect: regs `0x05..0x06` = `00 22`, `0x07` = `01`, `0x0A..0x0B` = `01 00`, `0x0C..0x0F` = `00`; class `stock`.
- Any other pad ID: STOP, wrong pad or wrong mapping.
- A `no ack` or `scl stuck low` error: the pad was asleep or the bus is jammed; touch it, wait, retry once. A jam clears only when power is removed (batteries out and USB out). No flash risk yet.

### Step 2. Enter the bootloader on Front Left

`pad enter --confirm front-left`. Sent: read reg `0x06`, the entry write `00 00 40 00 02 AA`, 1000 ms wait, Enter, then Get Flash Size.

- Expect: `result=ok`, silicon `0x0a48119a`, rev `0x00`, bootloader version byte 3 = `01` (the third byte of `blver`); size `first` `0x0049` or `0x004a` (component older than v1.40 or from v1.40, vendor), `last` `0x00ff`. Another `first` value: STOP, do not write.
- No reply (`result=noreply`/`framing`): wait 2 s, `pad enter --confirm front-left --resume` once. If still nothing, power-cycle. The stock application is untouched and valid, so the pad returns to normal.
- `wrongsilicon`: STOP; the gate stays closed. Power-cycle.
- Unrecoverable: none at this step, nothing was written to flash.

### Step 3. Read-only verify of stock `tp2` (currently blocked)

> **Blocked:** Do not run Steps 3 to 6 until the repeated-`Enter` `0x04` failure in [Section 7](#7-observed-on-hardware-2026-12-01) is resolved (test a read without the leading `0x00` write, and resolve `Sync 0x35` / `PADBLCSUM`-before-`verify` before Step 5).

`pad verify out/tp2.cyacd`. Sent: Verify Row for all 179 rows, Verify Checksum, Get Metadata.

- Expect: all 179 rows match; `csum` valid non-zero or status `0x05`; the 56 metadata bytes equal row 255 bytes 0..55, except possibly offset `0x11`.
- Any other mismatch pattern: STOP. Do not write, do not Exit, do not power-cycle until you inspect it; leave the pad in the bootloader.
- Unrecoverable: none; read-only.

### Step 4. Exit and confirm

`pad exit --confirm front-left`, finger on Front Left. Sent: Exit (validates, then starts the application), 2 s, `pad id`.

- Expect: `pad id` shows the stock class again; touches give `INT` and MIDI.
- If the pad stays in the bootloader (no `PADID` answer from an application, Enter still works): the stock application failed validation. Do step 5 at once, with the session left open.
- Unrecoverable: none expected; the image was not modified.

### Step 5. Stock-over-stock reflash

`pad enter --confirm front-left`, `pad restore --confirm front-left` (sha256 check, then every row), the built-in verify, `pad exit --confirm front-left`, `pad id`, touch test.

- Expect: each row's three lines `result=ok`, the final verify all ok (row 255 may differ by +1 in offset `0x11`, noted), `csum` valid, application running afterwards.
- A row failure (`result=status`, `mismatch`, `framing`, bus error): the tool stops. Do not Exit, do not power-cycle. Rerun `pad restore` (after `pad enter --confirm front-left --resume` if the prober was reset). The pad stays in the bootloader and accepts the rewrite.
- Unrecoverable: an interrupted flash that by chance (about 1 in 256 with an 8-bit sum) leaves a checksum-valid mixed image and is then power-cycled or Exited. Avoided by never leaving the session before a full verified write.

### Step 6. Custom minimal image

Sequence, each with the full session procedure of steps 2 and 5:

1. `pad flash target/padfw/tp2-minimal.cyacd --confirm front-left`, verify, `pad exit --confirm front-left`. Expect `pad id` regs `0x05..0x06` = `e1 22`, `0x0C..0x0F` = `43 59 01 01`, and Front Left never pulses `INT` (the image does no scanning, [cy8c4014-custom-fw.md](cy8c4014-custom-fw.md)).
2. Immediately prove escape hatch 1 (register `0x04` = `0xAA`): `pad enter --confirm front-left` (identity `result=ok`), then `pad restore --confirm front-left`, `pad exit --confirm front-left`, `pad id` back to `stock`.
3. In a second session prove escape hatch 2 (`INT` held low): flash minimal again, `pad exit --confirm front-left`, `pad inthold` (PB3 low for 10,000 ms by default; the image needs about 0.7 s of low at its assumed timing, which is unmeasured, so the long hold is the margin), then `pad enter --confirm front-left --resume` (the entry write is skipped; the pad is already in the bootloader), identity, `pad restore --confirm front-left`.
4. Only after both hatches are proven may any scanning image be flashed.

Failure meanings and recovery:

- Flash row failure: as step 5 (rerun, do not Exit). If the rerun reports status `0x03` on the same row, a reply was probably lost after the bootloader had already buffered half the row: run `pad enter --confirm front-left --resume`, then rerun. Whether Enter clears that buffer is not established. (open)
- After exit `pad id` shows nothing: the image may not be running. First try escape hatch 1 (`pad enter --confirm front-left`, without `--resume`; the 1000 ms wait covers a pad that is slow to wake). If that fails, `pad inthold` then `pad enter --confirm front-left --resume`. Do not power-cycle before trying both: a USB power-cycle also powers off the STM32, so if the pad hangs in `init_ports_and_clocks()` after `startup_pin_check()`, the STM32 cannot hold `PB3` low fast enough during boot unless a boot-time `PB3`-low override is built into the prober. Also verify `HSIOM_PORT_SEL3` is cleared before `startup_pin_check()` in `crates/hhkb-studio-re-tp/src/main.rs` before flashing `minimal`, because the stock bootloader holds `PB3` (`P3.2`) low ([Section 7](#7-observed-on-hardware-2026-12-01)).
- Enter after `exit` of a bad-checksum image answers at once: the bootloader stayed (F11); restore.

Unrecoverable cases, stated plainly:

- Every fault, unused interrupt and panic in the custom firmware returns to the bootloader (`default_handler` and the panic handler call `enter_bootloader`), so a crash after startup is recoverable. What remains is below.
- A checksum-valid image whose CPU never reaches its I2C or pin-escape code. The bootloader keeps launching it. Recovery would then depend on a power-up wait-for-command window that is not established (F5, F11; open). Front Left is lost; the other pads are unaffected unless that image also holds `SCL` or `SDA` low, in which case the whole pad bus is jammed at every power-up. The pin escape still works if the CPU runs. The minimal image exists to prove the hatches before any scanning image carries that risk.
- An interrupted flash that by chance (about 1 in 256 with an 8-bit sum) leaves a checksum-valid mixed image and is then Exited or power-cycled.

## 7. Observed on hardware (2026-12-01)

Steps 0 to 2 were run on Front Left. Nothing was written to its flash.

- **Step 1.** `pad id` on the sleeping pad returned `reg 0x06 = 0x22`, so the gate's identity check holds on hardware. (observed) The tail of the 32-byte read came back `0xFF` on three of four reads, which the tool classes as `other`; only `reg 0x06` gates entry.
- **Step 2.** The entry write reset the pad into its bootloader, which answered Enter on `0x09`: status `0x00`, silicon `0x0A48119A`, revision `0x00`, bootloader version bytes `3c 01 01`, flash rows first `0x004A`, last `0x00FF`. (observed) F2 is therefore confirmed from the pad side.
- **`INT` in bootloader mode.** `PB3` read low for as long as the pad stayed in its bootloader, and high in application mode. (observed)
- **A later Enter fails.** The Enter sent by `pad verify` to re-confirm the session, and five more sent by hand over the next minutes, each returned a well-formed reply with status `0x04` (data error): `01 04 00 00 FB FF 17`. Get Flash Size straight after the first Enter had succeeded. Because the gate needs a valid Enter reply, step 3 did not run. (observed)
- **Suspected cause.** The read sequence writes one `0x00` byte before each read (F3). If the bootloader takes that byte as the start of the next packet, every later packet is misframed. Not tested; the next experiment is a read without the leading write, on Enter only. (open)
- **Leaving.** The session was ended by removing power. Whether Front Left came back on its stock application has not been checked with a touch since. (open)
