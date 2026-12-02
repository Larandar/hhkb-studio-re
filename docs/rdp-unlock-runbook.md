# RDP 1 to 0 unlock and full-flash restore over ST ROM DFU

This runbook takes the STM32L433RCT6 from readout protection level 1 to level 0 through ST's ROM DFU (`0483:df11`). It then writes the verified full-flash snapshot back, so PFU's bootloader, the app record and the prober come back byte for byte. This is the only step in the project that can brick the keyboard for good. Every command below is checked against the source named next to it, and anything that has not been checked says so.

The mass erase is not the danger. It is expected and the snapshot undoes it. The danger is the option bytes. Writing `0xCC` to the RDP byte sets level 2, and level 2 can never be undone: ROM DFU and SWD are gone for good. The procedure never writes an option byte directly. Its only option-byte change is ST's own Read Unprotect command.

Confidence tags follow [README.md](../README.md#confidence-tags) (`(observed)`, `(read)`, `(likely)`, `(open)`), plus `(ST)` for the cited ST manual and `(src)` for `dfu-util` 0.11 source or man page. Nothing tagged `(ST)` or `(src)` has run on this unit.

## Sources

| Tag | Document | Version used | Where |
| --- | --- | --- | --- |
| AN3156 | USB DFU protocol used in the STM32 bootloader | Rev 11 (Nov 2019), from a mirror | <http://nic.vajn.icu/PDF/STMicro/ARM/STM32F7/USB_DFU_Protocol_Used_in_the_STM32_Bootloader.pdf>. ST's current Rev 19 (<https://www.st.com/resource/en/application_note/an3156-how-to-use-usb-dfu-protocol-in-bootloader-on-stm32-mcus-stmicroelectronics.pdf>) refused automated download, so the quotes below are **not checked against Rev 19**. AN3156 §1: "There is no difference in terms of protocol (requests and commands) between different bootloader DFU versions." |
| AN2606 | STM32 microcontroller system memory boot mode | Rev 62 (Mar 2024) | <https://www.st.com/resource/en/application_note/an2606-stm32microcontroller-system-memory-boot-mode-stmicroelectronics.pdf>, §66 "STM32L43xxx/44xxx devices", Table 2. A newer Rev 71 exists and was not checked. |
| RM0394 | STM32L41x to L46x reference manual | Rev 5 (Dec 2024) | <https://www.st.com/resource/en/reference_manual/rm0394-stm32l41xxx42xxx43xxx44xxx45xxx46xxx-advanced-armbased-32bit-mcus-stmicroelectronics.pdf>, §2.6, §3.4, §3.5.1 |
| dfu-util | dfu-util 0.11, the version this flake's nixpkgs pins (`nix eval nixpkgs#dfu-util.version` gives `0.11`) | 0.11 | <https://dfu-util.sourceforge.net/releases/dfu-util-0.11.tar.gz>: `src/dfuse.c`, `src/main.c`, `src/dfuse_mem.c`, `doc/dfu-util.1` |
| L433 listing | Third-party `dfu-util -l` output and option-byte read on an STM32L433 | 2018 forum post | <https://www.mikrocontroller.net/topic/402357> |

## Tool: `dfu-util`, not `STM32_Programmer_CLI`

I use `dfu-util` 0.11, which is already in `devShells.default` (`pkgs.dfu-util`, along with `dfu-suffix` and `dfu-prefix`).

- **Its unprotect is ST's dedicated command and nothing else.** `-s <addr>:force:unprotect` sends one `DFU_DNLOAD` with `wValue = 0` and the single byte `0x92`, then one `DFU_GETSTATUS`, then exits. `dfuse.c:219-220` is `} else if (command == READ_UNPROTECT) { buf[0] = 0x92; length = 1;`. `dfuse.c:269` is `if (command == READ_UNPROTECT) return ret;`, which returns after the first status poll. `dfuse.c:731-737` refuses the command without `force` ("can only be used with force") and then prints `Device disconnects, erases flash and resets now`. (src) That byte is AN3156 §5.4's Read Unprotect: "wValue = 0 and the first byte of the buffer sent by the host is 0x92. The buffer length should be only 1 byte". (ST)
- **Without `force`, the write path refuses anything outside the alt setting's memory map.** `dfuse.c:450-453` and `:467-470` (`Last page at 0x%08x is not writeable`, `Page at 0x%08x is not writeable`) run before any erase. (src)
- **Open source.** Every behavior above is verified against `dfu-util` 0.11 source lines.
- **ST's CLI was rejected.** `STM32_Programmer_CLI` is closed source and is not in nixpkgs (`nix search nixpkgs stm32` lists only `stm32cubemx`, `stm32flash`, and `stm32loader`). In ST's `STM32CubeProgrammer` manual (`UM2237`), its RDP change is a generic option-byte write, `-ob rdp=<value>`. The same syntax with `0xCC` sets level 2. Whether it uses `0x92` or a raw option-byte write over DFU is unverified. (open)

## Before and after

| Item | Before (read from the running prober) | After, if the procedure succeeds |
| --- | --- | --- |
| `FLASH_OPTR` | `ffeff8bb`, RDP `0xBB` = level 1 (read) | `ffeff8aa`, RDP `0xAA` = level 0 (ST: RM0394 §3.4.1 ST production value `0xFFEF F8AA`) |
| `FLASH_PCROP1SR` | `ffffffff` (read) | `ffffffff` (likely) |
| `FLASH_PCROP1ER` | `ffff0000`: `PCROP_RDP` = 1, no PCROP area (read) | `ffff0000`, or `7fff0000` if `PCROP_RDP` was cleared (open, see [Where the sources disagree](#where-the-sources-disagree)) |
| `FLASH_WRP1AR` / `WRP1BR` | `ff00ffff` / `ff00ffff`, no WRP (read) | unchanged (likely) |
| Flash `0x08000000..0x0803FFFF` | PFU bootloader, app record, prober (read) | byte-identical to `full-flash-256k.bin` |
| OTP `0x1FFF7000` | blank (read) | unchanged: "The OTP area is not affected by mass erase" (ST: RM0394 §3.5.1) |

Apart from RDP, every option byte on this unit already equals ST's production value (ST: RM0394 §3.4.1 lists `0xFFEF F8AA`, `0xFFFF FFFF`, `0xFFFF 0000`, `0xFF00 FFFF`, `0xFF00 FFFF`). So both ST descriptions of what Read Unprotect does to the other option bytes predict the same `OPTR` and WRP values here.

## Go/no-go checklist

Run the checklist from the **repo root** inside `nix develop` (bash). Prerequisite: a verified full-flash dump (`full-flash-256k.bin`, dumped via `nu toolkit/mod.nu fw probe dump 0x08000000 0x40000 --out private~/flash-backup-2026-12-01/full-flash-256k.bin --timeout 30sec`; the tool saves it only if its length and CRC-32 match the `+CRC:` line the device sends) and a freshly built `out/hhkb-studio-re-prober.bin`. Any "no-go" ends the session before the keyboard enters DFU.

| # | Check | Command | Go if | No-go if |
| --- | --- | --- | --- | --- |
| G1 | Backup hashes & prober binary | `(cd private~/flash-backup-2026-12-01 && sha256sum -c SHA256SUMS) && ls -l out/hhkb-studio-re-prober.bin` | all backup files pass `OK` and `out/hhkb-studio-re-prober.bin` is present | any `FAILED` or missing prober binary |
| G2 | Second copy off this machine | `sha256sum full-flash-256k.bin` on the other machine or medium | matches your backup's SHA-256 (`d7cb7e36...52e545c` on the reference 2026-12-01 backup) | no off-machine copy, or a different hash |
| G3 | Snapshot is raw, with no DFU suffix or prefix dfu-util would strip | `dfu-suffix --check private~/flash-backup-2026-12-01/full-flash-256k.bin; echo "suffix_exit=$?"` then `dfu-prefix --check private~/flash-backup-2026-12-01/full-flash-256k.bin` | `suffix_exit=65` (`Valid DFU suffix needed`) and no `contains ... prefix` line | `contains a DFU suffix` or `contains ... prefix`: dfu-util would write fewer than 262,144 bytes (src: `dfu_file.c`, `dfuse.c:569-573`) |
| G4 | Tool version | `dfu-util -V \| head -1` | `dfu-util 0.11` | anything else: the source checks above no longer apply |
| G5 | Option bytes as expected | `nu toolkit/mod.nu fw probe info` | `optr=ffeff8bb`, `rdp=1`, `pcrop1sr=ffffffff`, `pcrop1er=ffff0000`, `wrp1ar=ff00ffff`, `wrp1br=ff00ffff` | any difference |
| G6 | ROM bootloader revision | `nu toolkit/mod.nu fw probe dump 1FFF6FF2 1 --rawlines` | data byte `10` | data byte `ff` is still a go. AN2606 Table 146 lists V9.1 limitations for that ID: a misconfigured CRS (Clock Recovery System) that "may lead to random USB communication errors", and DFU writes corrupted "if the buffer size is larger than 256 bytes and not multiple of 8 bytes". dfu-util writes 2,048-byte chunks. Expect possible stalls and use a short cable. (ST) |
| G7 | Power and link | (none) | batteries out, USB-only power, short known-good data cable straight into a root port (no hub, no dock), host on mains, suspend disabled | any of these missing |
| G8 | USB access | `nu toolkit/mod.nu --elevate sudo fw access` (its rule covers `0483:df11`) or the NixOS module's udev rule | `dfu-util -l` works as a user | otherwise add `sudo`/`run0` to every `dfu-util` line |
| G9 | Work directory | `mkdir private~/rdp-unlock && cd private~/rdp-unlock` | empty directory, ignored by git (`*~`) | it already contains `r*.bin`: dfu-util opens upload files with `O_EXCL` and refuses to overwrite (src: `main.c:718`) |
| G10 | PFU's bootloader (and stock `MAIN`, if restoring stock) do not write option bytes | Disassemble with `arm-none-eabi-objdump -D -b binary -m arm -M force-thumb --adjust-vma=0x08000000 ../flash-backup-2026-12-01/full-flash-256k.bin` (first 24 KiB, and `out/mcu-stock.bin` if restoring stock) and verify no writes to `FLASH_OPTKEYR` (`0x4002200C`), `FLASH_OPTR` (`0x40022020`), or `FLASH_CR.OBL_LAUNCH` (bit 27); quick literal sanity check: `head -c 24576 ../flash-backup-2026-12-01/full-flash-256k.bin \| LC_ALL=C grep -caUP '\x3b\x2a\x19\x08\|\x7f\x6e\x5d\x4c'` | disassembly confirms no option-byte writes and grep returns `0` | any `OPTKEYR`/`OPTR`/`OBL_LAUNCH` write: stop before R3 (a literal grep alone does not rule out `movw`/`movt`) |

## Procedure

Run each step from `private~/rdp-unlock/` (hence `../../toolkit/mod.nu` for toolkit calls). Paste each step's output into a log and read it against "Expect" before going on. `${PIPESTATUS[0]}` is bash.

| Step | Action | Chip state afterwards |
| --- | --- | --- |
| R1 | Enter ROM DFU with SW1 | RDP 1, flash intact |
| R2 | List the DFU alt settings | unchanged |
| R3 | Read Unprotect (`0x92`) | RDP 0, flash erased, chip resets on its own |
| R4 | Wait for ROM DFU to come back | RDP 0, flash erased |
| R5 | Read option bytes and blank-check flash | unchanged |
| R6 | Write the snapshot to `0x08000000` | RDP 0, snapshot in flash |
| R7 | Read back and compare | unchanged |
| R8 | Read option bytes again | unchanged |
| R9 | Power-cycle out of DFU, check the prober | prober running, RDP 0 |
| R10 | Round-trip through PFU's bootloader | prober (re)flashed through `04fe:0015` |

### R1: enter ROM DFU

Start with the prober running (`nu ../../toolkit/mod.nu fw status` gives `device: prober`). Keep paired BLE hosts out of range or off: the nRF52 stays powered and sends unsolicited frames on `USART2` (`PA2`/`PA3`, [bt-protocol.md](bt-protocol.md)), which ST's ROM also listens on (along with `I2C2`, `I2C3`, and `SPI2` on key-matrix pins; ST: AN2606 Table 145). Hold SW1 under the space bar for about 5 s, then release it, touching no other key until R9.

```sh
lsusb -d 0483:df11
nu ../../toolkit/mod.nu fw status
```

- **Expect.** One `ID 0483:df11 STMicroelectronics STM Device in DFU Mode` line (the name comes from `usb.ids`, likely), and `device: rom-dfu`. Entry by SW1 is (observed).
- **Stop if.** It does not enumerate after two tries. See row D1.

### R2: list the alt settings

```sh
dfu-util -l -d 0483:df11 2>&1 | tee r2-list.txt
```

- **Expect four alt settings.** This is the layout reported on another STM32L433, so here it is (likely):

  ```text
  alt=0, name="@Internal Flash  /0x08000000/0128*0002Kg"
  alt=1, name="@Option Bytes  /0x1FFF7800/01*040 e"
  alt=2, name="@OTP Memory /0x1FFF7000/01*0001Ke"
  alt=3, name="@Device Feature/0xFFFF0000/01*004 e"
  ```

- **What the alt strings mean.** dfu-util reads `0128*0002Kg` as 128 pages of 2 KiB, type `g` = readable, erasable and writable (`memtype & 7`). It reads `01*040 e` as one segment of 40 bytes: `040` goes through `%d`, so it is decimal 40, the five option double words `0x1FFF7800..0x1FFF7827` of RM0394 Table 11. (src: `dfuse_mem.c`, ST)
- **Stop if.** Alt 0 is not `0x08000000` with 128 × 2 KiB, or alt 1 is not at `0x1FFF7800`. Power-cycle out. Nothing has changed.

### R3: Read Unprotect

This is the only command in the runbook that changes the option bytes.

```sh
dfu-util -d 0483:df11 -a 0 -s 0x08000000:force:unprotect 2>&1 | tee r3-unprotect.txt; echo "exit=${PIPESTATUS[0]}"
```

- **What it sends.** No file is involved. With `-s` and no `-D`/`-U`, dfu-util enters DfuSe command mode (src: `main.c:397-401`). It sends `0x92`, polls status once, sleeps `bwPollTimeout`, and exits. It never polls a second time and never writes data (src: `dfuse.c:219-220`, `:269`, `:731-737`). The address is ignored for this command. `-a 0` is required: without it, four interfaces match.
- **Expect.** `Determining device status...`, `DFU state(2) = dfuIDLE`, one `DfuSe interface name:` line per alt, then `Device disconnects, erases flash and resets now` and `exit=0`. (src)
- **What the chip does.** "The Read Unprotect command is effectively executed only when a DFU_GETSTATUS request is issued by the host. If the status returned by the device is not dfuDNBUSY, then an error has occurred. After this operation, the device removes the read protection and, consequently, both the internal Flash memory and the embedded RAM are fully erased. Hence, just after executing this command, the device disconnects itself and executes a system reset." (ST: AN3156 §5.4) RM0394 §3.5.1 describes the hardware side of an RDP decrease as "Full Mass erase … Backup registers and SRAM erase … Options page erase … New options program". The whole erase covers 256 KiB, because `PCROP_RDP` = 1 and there is no PCROP area. (ST)
- **Wait 60 s without touching SW1 or the USB cable.** Do not press SW1 (drives `NRST`) and do not unplug.
- **Stop if.** You see `Wrong state after command "READ_UNPROTECT" download` (exit 76) or `Error during special command "READ_UNPROTECT" get_status` (exit 74). See rows D3 and D4. Do not run R3 again without checking device state first.

### R4: wait for ROM DFU to come back

```sh
for i in $(seq 60); do lsusb -d 0483:df11 && break; sleep 1; done
```

- **Expect.** `0483:df11` comes back on its own. Erased flash should boot the ROM again with SW1 released (ST). On this part, `nSWBOOT0` = 1 and `nBOOT1` = 1, so with `BOOT0` low the chip boots system memory when the main flash is empty: AN2606 Table 2, Pattern 16, "Boot0(pin) = 0, nBoot0_SW(bit) = 1 and main flash memory empty". RM0394 Table 6 footnote: "A flash empty check mechanism is implemented to force the boot from system flash if the first flash memory location is not programmed (0xFFFF FFFF)". Whether it does so on this unit is (open).
- **Caveat.** The empty flag "is updated only during the loading of option bytes" (power-on, or `OBL_LAUNCH`, which "generates a reset") (ST: RM0394 §2.6, §3.4.2). AN3156 says only "system reset". ST does not say whether the L43x ROM's reset after `0x92` reloads option bytes. (open)
- **If it is absent after 60 s.** Unplug USB, wait 5 s, and replug without SW1. A power-on reloads the option bytes and runs the empty check. If it is still absent (note: the nRF52 sends unsolicited boot frames on `USART2` after power-on, which can race ST's ROM auto-baud detection), wait 2 s and hold SW1 for 5 s. See row D5.

### R5: confirm RDP 0 and an erased flash

```sh
dfu-util -d 0483:df11 -a 1 -s 0x1FFF7800 -U r5-ob.bin 2>&1 | tee r5-ob.txt; echo "exit=${PIPESTATUS[0]}"
od -A x -t x4 -v r5-ob.bin
```

- **Expect from dfu-util.** `Limiting upload to end of memory segment, 40 bytes` (src: `dfuse.c:376`). AN3156 §4.1 requires that "for the option bytes read size has to be equal to the option byte block size", which is why the length is left to the alt descriptor.
- **Expect from `od`.** Each double word is the value followed by its complement (RM0394 Table 11 and §3.4.2). The pattern is (read) from this unit's raw `bb f8 ef ff 44 07 10 00 ff ff ff ff 00 00 00 00`:

  ```text
  000000 ffeff8aa 00100755 ffffffff 00000000
  000010 ffff0000 0000ffff ff00ffff 00ff0000
  000020 ff00ffff 00ff0000
  000028
  ```

- **Per-line confidence.** Line 1 is (ST). Lines 2 and 3 are (likely): `0x1FFF7810..` was never read raw on this unit, and `ffff0000 0000ffff` may read `7fff0000 8000ffff` (see [Where the sources disagree](#where-the-sources-disagree)).
- **Stop if.** The first word is not `ffeff8aa`, or WRP is not `ff00ffff`. Also stop if the PCROP start (`0x08`) is not above the end (`0x10`) in their low 16 bits, which would mean a PCROP area now exists. See row D6. **Do not write option bytes to "fix" it.**

Then the blank check:

```sh
dfu-util -d 0483:df11 -a 0 -s 0x08000000:262144 -U r5-flash.bin 2>&1 | tee r5-flash.txt; echo "exit=${PIPESTATUS[0]}"
head -c 262144 /dev/zero | tr '\0' '\377' > ff-256k.bin
cmp r5-flash.bin ff-256k.bin && echo BLANK
```

- **Expect.** `exit=0` and `BLANK`. A refused upload (`dfuERROR`) means RDP is still 1: "If the Flash memory read protection is enabled, the read operation is not performed" (ST: AN3156 §4.1).
- **Stop if.** It is not blank. See row D6.

### R6: write the snapshot

```sh
sha256sum ../flash-backup-2026-12-01/full-flash-256k.bin
dfu-util -d 0483:df11 -a 0 -s 0x08000000 -D ../flash-backup-2026-12-01/full-flash-256k.bin 2>&1 | tee r6-write.txt; echo "exit=${PIPESTATUS[0]}"
```

- **Check the hash first.** It must match your verified full-flash backup's SHA-256 (`d7cb7e36…f52e545c` on the reference 2026-12-01 backup). Never write an unproven synthetic image.
- **Expect, in order.**
  - `dfu-util: Warning: Invalid DFU suffix signature`
  - `dfu-util: A valid DFU suffix will be required in a future dfu-util release`
  - `Downloading element to address = 0x08000000, size = 262144`
  - `Erase` and `Download` progress bars
  - `File downloaded successfully`
  - `exit=0`

  (src: `dfu_file.c`, `dfuse.c:572`, `:580`)
- **How dfu-util writes.** It erases each 2 KiB page, then writes transfer-size chunks after a Set Address Pointer each time. The size dfu-util uses is the one the device reports, likely 2048 (src: `dfuse_dnload_element`, `dfuse.c:439`).
- **Do not add `force`, `:leave`, `:mass-erase` or `-R`.**
- **Stop if.** The `size =` line is not `262144`, or there is any error. See row D7.

### R7: read back and compare

```sh
dfu-util -d 0483:df11 -a 0 -s 0x08000000:262144 -U r7-readback.bin 2>&1 | tee r7-readback.txt; echo "exit=${PIPESTATUS[0]}"
cmp r7-readback.bin ../flash-backup-2026-12-01/full-flash-256k.bin && echo IDENTICAL
sha256sum r7-readback.bin
```

- **Expect.** `IDENTICAL`, and your backup's SHA-256 (`d7cb7e367409910364ed99cb0336d91b020d076d6d8370b357a2f9b7f52e545c` on the reference 2026-12-01 backup). Read-back is possible only because RDP is now 0. `r7-readback.bin` contains PFU's code: keep it under `private~/`.
- **Stop if.** They differ. See row D7.

### R8: option bytes unchanged by the write

```sh
dfu-util -d 0483:df11 -a 1 -s 0x1FFF7800 -U r8-ob.bin 2>&1 | tee r8-ob.txt; echo "exit=${PIPESTATUS[0]}"
cmp r8-ob.bin r5-ob.bin && echo SAME
```

- **Expect.** `exit=0` and `SAME`.
- **Stop if.** `exit` is non-zero or `r8-ob.bin` differs from `r5-ob.bin`. Save `r8-ob.bin` and do not write option bytes; inspect the diff before leaving DFU (see row D6/D10).

### R9: leave DFU by power cycle

Unplug USB, wait 5 s, and replug without SW1.

- **Why not `:leave` or an SW1 tap.** RM0394 §2.6: the empty flag stays set after programming a virgin device until "a power reset or setting of OBL_LAUNCH bit". A system reset could therefore land back in ROM DFU. `:leave` is a jump, not a reset (AN3156 §5.5). (ST)

```sh
nu ../../toolkit/mod.nu fw status
nu ../../toolkit/mod.nu fw probe info
```

- **Expect.** `device: prober`, then `optr=ffeff8aa`, `rdp=0`, `pcrop1sr=ffffffff`, `pcrop1er=ffff0000` (or `7fff0000`), `wrp1ar=ff00ffff`, `wrp1br=ff00ffff`.
- **Stop if.** You get `rdp=1`, or ROM DFU instead of the prober, or nothing at all. See rows D8 and D9.

### R10: PFU's bootloader still works

```sh
nu ../../toolkit/mod.nu fw probe boot
nu ../../toolkit/mod.nu fw status
nu ../../toolkit/mod.nu fw flash prober
# Power-cycle: unplug USB, wait 5 s, replug, then:
nu ../../toolkit/mod.nu fw status
nu ../../toolkit/mod.nu fw probe info
```

- **Expect, in order.**
  1. `device: bootloader` (`04fe:0015`).
  2. A successful flash.
  3. `device: prober`.
  4. `rdp=0` still. PFU's bootloader has now run its erase and write path at RDP 0 without raising RDP.
- **What changes.** From here the flash differs from the snapshot in the app and the app record only, which is expected.
- **Optional.** `nu ../../toolkit/mod.nu fw restore` puts stock back by the normal path. Check `rdp=0` again after stock has booted, through the prober or later over SWD.

## Brick hazards and guards

| Hazard | Effect | Guard |
| --- | --- | --- |
| Writing `0xCC` (with complement `0x33`) to the RDP byte | Level 2: "the boot from System memory (boot loader mode) are no more available", debug is disabled, and "the level 2 cannot be removed at all: it is an irreversible operation" (ST: RM0394 §3.5.1). Code running from flash can still program main flash, so PFU's HID path would likely keep working. | Never run `dfu-util -a 1 ... -D`, and never `-D` to `0x1FFF7800`: alt 1 is writable and a raw write goes straight into the option bytes. In the L433 listing thread, a 4-byte `-D` there was reported to take effect even though dfu-util printed an error. Never use `STM32_Programmer_CLI -ob`. The only option-byte change in this runbook is R3. |
| Any other raw option-byte write | `nSWBOOT0 = 0, nBOOT0 = 1` turns off both the `BOOT0` pin and the empty check (ST: RM0394 §2.6), so SW1 can no longer reach ROM DFU. `nBOOT1 = 0` makes SW1 boot SRAM1 instead (RM0394 Table 6). | Same as above. Read option bytes with `-U` only. |
| Power loss during R3's option-byte programming | A word/complement mismatch forces defaults at the next load: "For RDP option, the value of mismatch is the default value 'Level 1'". `USR OPT` goes to all ones except `BOR_LEV`, and PCROP goes to "all memory protected" (ST: RM0394 §3.4.2). All-ones `USR OPT` keeps `nSWBOOT0 = 1` and `nBOOT1 = 1`, so SW1 still reaches ROM DFU. Level 2 needs `0xCC` and `0x33` exactly (RM0394 Table 12). Programming only clears bits, and `0xAA` keeps bit 1 set while `0xCC` clears it, so a cut-short write of `0xAA` cannot produce `0xCC`. (likely) | Batteries out, mains-powered host, and no touching the cable or SW1 for 60 s after R3. |
| Interrupted mass erase (power, or SW1 pressing `NRST`) | RM0394 Figure 4 orders the decrease as mass erase, then option page erase, then programming. An interrupt before the option erase leaves RDP 1 and a partly erased flash (likely). | Same as above. Recovery is row D4. |
| Wrong address in R6 | Without `force`, dfu-util refuses any range outside alt 0's map before erasing (src: `dfuse.c:450-453`). An address inside the map but not `0x08000000` would place the image off by that amount. | Copy the R6 line exactly and check `address = 0x08000000, size = 262144`. R7 catches any mismatch, and at RDP 0 it can be rewritten. |
| Wrong file in R6 | A non-snapshot image means a different bootloader, app record or app. | Run G3, check the hash right before R6, then R7. |
| Something re-raises RDP | Raising RDP needs no mass erase, so it is silent (RM0394 §3.5.1). The project's own images hold no option-key literal and only read `FLASH_OPTR` (`crates/hhkb-studio-re-board/src/shell.rs`). The stock `MAIN` in `out/mcu-stock.bin` also holds none, but it holds no `FLASH_KEYR` literal either, so the search proves nothing there (read). Whether PFU's bootloader enforces RDP is (open). | G10, then `rdp=0` checked after R9 and again after R10. |

## Failure decision table

ROM DFU lives in system memory, "never accessible for program/erase operation" (ST: RM0394 §3.5.1). It stays reachable through SW1 (`BOOT0` high) as long as RDP is not 2 and `nSWBOOT0`/`nBOOT1` stay at 1.

| # | Where | Symptom | Chip state | ROM DFU reachable | Action | Recoverable |
| --- | --- | --- | --- | --- | --- | --- |
| D1 | R1 | No `0483:df11` after SW1 | RDP 1, flash intact | yes | Tap SW1 or power-cycle, then retry. Keep other keys untouched (the ROM may have locked onto `USART2`/`I2C`/`SPI` traffic, likely). | yes, nothing changed |
| D2 | R2 | Alt layout differs | RDP 1, flash intact | yes | Stop. Power-cycle out and record `r2-list.txt`. | yes, nothing changed |
| D3 | R3 | `Wrong state ... download`, exit 76 | Command refused: "not dfuDNBUSY, then an error has occurred" (ST). RDP 1, flash intact (likely) | yes | Power-cycle, re-enter DFU, and run R2 and R3 once more. If it repeats, stop. | yes |
| D4 | R3 | `Error ... get_status`, exit 74, or a USB error | Unknown: the command may have run before the link dropped | yes | Wait 60 s, then do R4 and R5 (remove any existing `r5-*.bin` first because `dfu-util -U` uses `O_EXCL`). If `r5-ob.bin` reads at all and starts `ffeff8aa`, carry on. If the upload is refused, RDP is still 1, so repeat R3. Read Unprotect at RDP 0 is harmless: "the whole RAM is cleared … and the Flash memory is not erased" (ST: AN3156 §3) | yes |
| D5 | R4 | No re-enumeration in 60 s | RDP 0 and erased (likely), or a reset without option reload | yes, via POR or SW1 | Power-cycle; if that fails (or nRF52 boot traffic on `USART2` raced USB DFU), wait 2 s and hold SW1 for 5 s. Then R5. | yes |
| D6 | R5 | Option bytes or blank check unexpected | RDP 0, if the read worked | yes | Stop. Keep `r5-*.bin`. Write no option bytes. If only `PCROP1ER` differs (`7fff0000`), that is the open point below: go on. If the flash is not blank, still go on to R6 (dfu-util erases each page first), but record it. | yes for flash; option bytes: see D10 |
| D7 | R6/R7 | Write error, wrong size, or a read-back mismatch | RDP 0, flash partly written | yes, via SW1 if the flash is no longer empty | Re-enter DFU if needed, remove any existing `r7-readback.bin` (`O_EXCL`), and repeat R6 and R7. At RDP 0 this can be repeated without limit. | yes |
| D8 | R9 | ROM DFU appears instead of the prober, or nothing does | RDP 0, flash as written | yes (SW1) | Hold SW1, remove any existing `r7-readback.bin` (`O_EXCL`), then repeat R7. If R7 is `IDENTICAL`, PFU's bootloader is refusing to boot or hanging (open): stay in DFU and record it. Flashing the prober through ROM DFU needs a record and bootloader analysis first. | yes for access; the PFU behavior is open |
| D9 | R9/R10 | `rdp=1` | Level 1 again, flash readable only by code running from it | yes, but locked out of flash | Stop. Flash nothing. Record which boot raised it. PFU's HID path still works. A second R3 erases again. | yes, by repeating the whole runbook |
| D10 | any | `rdp=2`, or ROM DFU never appears with SW1 held | Level 2, or the boot pins are disabled by option bytes | no | Level 2: nothing can be done (ST: RM0394 §3.5.1). A boot-option error at RDP 0 could only be undone over SWD (`T15`/`T16`, not soldered yet). | **no** |

Only D10 cannot be recovered, and only a direct option-byte write that this runbook never makes can cause it. The one documented path to D10 that this runbook cannot rule out is PFU's own code raising RDP to 2 when it boots (open, see G10).

## Where the sources disagree

- **Option bytes after Read Unprotect.** AN3156 Table 4 note 3: "The option byte area is reset to default values." RM0394 §3.5.1: "The user options except PCROP protection are set to their previous values … PCROP is disable." RM0394's `PCROP1ER` description adds that `PCROP_RDP` "is reset after a full mass erase due to a change of RDP from Level 1 to Level 0". On this unit, both readings give `OPTR = ffeff8aa` and WRP `ff00ffff`. `PCROP1ER` may read `ffff0000` or `7fff0000`, and either value leaves no PCROP area. (open)
- **Option-byte reads at RDP 1.** RM0394 Table 13 allows reading option bytes from the bootloader at level 1. AN3156 §4.1 says the bootloader refuses all reads "whatever the target". The runbook does not depend on it: R5 reads them at RDP 0 only.
- **Option-byte size.** RM0394 Table 8 lists "0x1FFF 7800 - 0x1FFF 780F, 16, Option bytes", while Table 11 lists five double words, 40 bytes. The L433 descriptor (`01*040`) and the L433 forum read (40 bytes) agree with Table 11 (likely).

## What changes afterwards

- **ROM DFU becomes a full recovery path.** With SW1 held, ROM DFU can read and write the whole flash, and SWD on `T15`/`T16` can debug and program once it is soldered (ST: RM0394 Table 13 applies its "No" entries to level 1 only).
- **SWD attach may need connect-under-reset.** `AT+LEDTEST`, and any future LED driver, takes `PA14`/`SWCLK`. In that case attach with `NRST` held via SW1. (likely)
- **An erased chip boots into ROM DFU by itself** until the next power-on after programming (ST: RM0394 §2.6). A full erase is now self-recovering. It also means a system reset right after programming an empty chip lands in ROM, not in the new code.
- **Anyone with the keyboard and a USB cable can read the flash, PFU's bootloader included.**
- **Raising RDP back to 1 later.** Set `PCROP_RDP` = 1 when no PCROP area is defined: "it is mandatory" (ST: RM0394 §3.5.1). Never use `0xCC`.
- **Docs to update after unlocking:**
  - [README.md](../README.md) "What we found" (RDP 1 locks SWD and ROM DFU) and its "Phase 2" row.
  - [hardware.md](hardware.md) MCU paragraph and SW1 section ("Under RDP 1, ROM DFU cannot read or write flash").
  - [flash-path.md](flash-path.md) title, "Why RDP 1 does not stop you", and "Last-resort recovery with SW1".
  - [firmware.md](firmware.md) ("Because the MCU ships at RDP level 1, SWD cannot program or debug flash").
  - `toolkit/lib/dump.nu` header note (DFU flash upload is refused at RDP 1) and `inspect` comment (says "64 bytes" for alt 1, whereas dfu-util reads `040` as 40, src).
- **What stays true.** The failsafes in [firmware.md](firmware.md) (`AT+BOOT`, watchdog, USB timeout, fault handlers) and `fw restore` are unchanged, since they go through PFU's bootloader.

## Unverified on this unit

1. `0x92` executing on this chip, and the L43x ROM's behavior after it: disconnect, erase, reset.
2. ROM DFU re-enumerating by itself on empty flash, and whether the reset after `0x92` reloads option bytes.
3. The alt-setting strings, the 40-byte option-byte block, and the device's transfer size (2048 is likely).
4. The ROM bootloader's Version Information ID (`0x10` or `0xFF`), until G6 is run.
5. The raw option-byte words at `0x1FFF7810..0x1FFF7827` and the value of `PCROP_RDP` afterwards.
6. ROM DFU write and read throughput and stability on this unit's USB path (V9.1 CRS limitation if the ID is `0xFF`).
7. PFU's bootloader booting the restored snapshot at RDP 0, and not raising RDP (option-byte write audit in G10 still pending).
8. Battery-powered behavior, so all of this assumes USB power only.
9. ST's current AN3156 Rev 19 and AN2606 Rev 71 wording; the quotes come from Rev 11 and Rev 62.
