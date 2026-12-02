# Counter-test protocol

These hardware tests settle open claims in [led-protocol.md](led-protocol.md), [bt-protocol.md](bt-protocol.md), [i2c-lease.md](i2c-lease.md), the RMK pad driver, and the custom pad firmware. Each test names the hypotheses it separates and the decision that follows from its result.

## Method

1. **One variable per run.** A run changes one thing: a pin state, the power source, or the firmware image. Never change the code and the hypothesis under test in the same iteration. First flash, run, and record. Then interpret. Then change the code.
2. **Fixed, labeled steps.** Each test is a fixed table of steps with fixed hold times. A blank gap separates the steps: rail off, every pin released. The firmware prints one log line at the moment it applies each step. It never prints the expected outcome, so the observer is not primed.
3. **Log everything.** Save the full console output under `captures/<area>/<test>-<power>.txt`. Film every visual test with a phone that shows the LEDs, and the terminal if possible. Keep the video.
4. **Record before interpreting.** Fill in the result sheet step by step, by step number, before you read the predictions below.
5. **Readback first.** A run with any `+LEDERR` line, or with a register readback that disagrees with the requested state, is void. Fix the cause and rerun it. Do not interpret it.
6. **Report contradictions.** A result that matches no hypothesis is still a result. Record it as observed.

### Visual result codes

Record each LED separately as `L1..L4`:

| Code | Meaning |
| --- | --- |
| `B` | Bright |
| `d` | Dim |
| `f` | Faint glow, visible only in a dark room |
| `-` | Off |

Add the color if it differs from the color the step requested. For example, `L1=B L2=- L3=f(R) L4=-`.

### Power sources

| Code | Setup |
| --- | --- |
| `usb` | USB only, no batteries |
| `usbbat` | USB with batteries inserted |
| `bat` | Batteries only. Start the test in `loop` mode over USB, wait for the first sync marker, then unplug USB. The run goes on without the host: the LED steps keep their timing and the log stops. Note whether the batteries are fresh or used, and their voltage if you have a meter. |

**P0 pre-check, done once.** Run `AT+LEDTEST=odmux,loop,power=usbbat` with batteries in, then unplug USB. If the green triple-flash sync marker keeps cycling, battery runs are possible. If the prober resets, report it and skip every `bat` run: the LEDs go dark, and about 20 s later the prober enters PFU's bootloader because USB never enumerated (remove the batteries to power-cycle out of it).

### Running a test

- **Timed runs.** For example:

  ```sh
  mkdir captures/led
  nu toolkit/mod.nu fw probe ledtest sel power=usb --timeout 200sec --rawlines | save captures/led/sel-usb.txt
  ```

  This sends `AT+LEDTEST=sel,power=usb`. The `--timeout` must exceed the test's total duration: when it expires, the host sends a newline, and any received byte aborts the test.
- **`manual` and `loop` runs.** These need an interactive terminal that logs. For example:

  ```sh
  picocom -b 115200 --logfile captures/led/sel-bat.txt /dev/serial/by-id/*HHKB_Studio_prober*
  ```

- **`AT+LEDTEST` options.** Add them after the test name, separated by commas:

  | Option | Effect |
  | --- | --- |
  | `hold=<ms>` | Step hold time, 500 to 30000 |
  | `gap=<ms>` | Blank gap between steps, 500 to 10000 |
  | `manual` | Keep each step applied after its hold until a key arrives, then the blank gap; `q` or Esc aborts. Not with `loop` |
  | `loop` | Repeat until any byte arrives, with a sync marker at the start of each cycle. Losing the host does not stop it: a log line the host does not take within 100 ms is dropped, logging stays off, and it resumes after one blank line once the host reads again |
  | `an` | Include the analog-mode steps (off by default) |
  | `power=usb\|usbbat\|bat` | Echoed into the log only |

### LED log format

| Line | When |
| --- | --- |
| `+LEDTEST: begin test=<name> steps=<N> hold=<ms> gap=<ms> power=<p>` | Start of the test |
| `+LEDSTEP: t=<ms> test=<name> step=<n>/<N> rail=<PH\|PL> PA4=<s> PA5=<s> PA6=<s> PA7=<s> PA8=<s> PA9=<s> PA10=<s> label=<text>` | Each step, as it is applied |
| `+LEDREG: step=<n> PA4=<state>/idr<0\|1> ... PA10=<state>/idr<0\|1> PA14=<state>/idr<0\|1>` | Register readback after each step |
| `+LEDERR: step=<n> pin=PAx want=<s> got=<s>/idr<0\|1>` | Readback mismatch; the test aborts |
| `+LEDGAP: t=<ms> after=<n>` | Each blank gap |
| `+LEDTEST: end test=<name>` | End of the test |

Pin state codes:

| Code | State |
| --- | --- |
| `OL` | Open-drain, driven low |
| `OZ` | Open-drain, released |
| `PH` | Push-pull high |
| `PL` | Push-pull low |
| `IN` | Input, no pull |
| `ID` | Input, pull-down |
| `IU` | Input, pull-up |
| `AN` | Analog |

`rail` is the state of `PA14`.

## Run so far

Results live in the document of the subsystem they concern; this list only says which tests have data.

| Test | State (2026-12-01) | Result recorded in |
| --- | --- | --- |
| `BT-1`, `BT-2` | Run; `BT-2` complete only from RMK, the prober loses reply bytes | [bt-protocol.md](bt-protocol.md#observed-on-hardware-2026-12-01) |
| `CT-P5` | Partly: `0x08`, `0x09`, `0x0b` read, `0x0a` not | [touchpad-protocol.md](touchpad-protocol.md) |
| `CT-P6` | Run with register reads instead of `AT+STRETCH`, which does not exist yet | [touchpad-protocol.md](touchpad-protocol.md) |
| `CT-C10` | Run: a held finger keeps its note under polling (`CT-P2` covers unread `INT`) | [touchpad-protocol.md](touchpad-protocol.md) |
| Pad flasher steps 0 to 2 | Run on Front Left; step 3 blocked | [pad-flasher.md](pad-flasher.md#7-observed-on-hardware-2026-12-01) |
| All LED tests, `BT-3..BT-7`, `CT-C1..CT-C6`, `CT-P1..CT-P4`, `CT-P7..CT-P9` | Not run (`CT-C7..CT-C9` are host-only unit checks) | - |

## LED tests

Preconditions for every LED test: the prober image is flashed with the `AT+LEDTEST` step engine. Run the tests in this order: `adc`, `rail`, `sel`, `bright`, `leak`, `odmux`. Use the `usb` power source first.

**Hypotheses** (see [led-protocol.md](led-protocol.md#topology-hypothesis)):

- **H1.** Each select drives a high-side switch. Its control node is pulled up to an LED rail above `VDD + |Vth|`. `LOW` = on, released = off, and push-pull `HIGH` also turns the LED on.
- **H2.** The select pin itself sources anode current. `HIGH` = on. This is the withdrawn model.
- **H3.** Each select drives a high-side switch referenced to a rail at or below `VDD + |Vth|`. `LOW` = on; push-pull `HIGH` = off.

### LED-1 `adc`: select-node voltage

- **Precondition (safety gate).** Before running `LED-1 adc` with `PA14 = PH` in analog (`AN`) mode: (1) check `PA4..PA7` pad types in the STM32L433 datasheet (`DS11449`) and measure the select-node voltage with a multimeter (`PA4`/`PA5` are believed to be 3.6 V `TT_a` pads; see [led-protocol.md](led-protocol.md#topology-hypothesis)), and (2) update `release_all()` in `crates/hhkb-studio-re-prober/src/led.rs` so it parks `PA4..PA10` in `OZ` instead of `AN` on exit.
- **Question.** Is a released select node pulled up? To what voltage? From which supply?
- **Command.** `nu toolkit/mod.nu fw probe ledtest adc power=usb --timeout 30sec --rawlines`. No visual output.
- **Procedure.** Colors stay `OZ` throughout. For rail `PL`, then rail `PH`, and for each of `PA4..PA7` (other selects `OZ`):
  1. Read `IDR` under `IN`, `ID`, and `IU`.
  2. Switch to `AN` for at most 5 ms: 8 ADC conversions at 640.5 cycles, plus `VREFINT`.
  3. Return the pin to `OZ`.
- **Output.** One line per pin and rail state:

  ```text
  +LEDADC: rail=<on|off> pin=PAx ch=<n> din=<0|1> dpd=<0|1> dpu=<0|1> raw_min=<n> raw_max=<n> mv=<n|sat> vdda=<mv>
  ```

- **Record.** Save the log. There is nothing to watch.

Predictions, rail on:

| Reading | Supports |
| --- | --- |
| `mv=sat` with `dpd=1` | H1: an external pull-up stronger than about 40 kΩ, above `VDDA` |
| `mv ≈ vdda` with `dpd=1` | H3 |
| `mv ≈ 0` with `din=0` | No pull-up. Contradicts stock's off state; stop and investigate |
| `din=1`, `dpd=0` | A weak pull-up, above about 100 kΩ |

Predictions, rail off:

| Reading | Means |
| --- | --- |
| `mv ≈ 0` | The pull-up comes from the switched LED rail |
| `mv ≈ vdda` or `sat` | The pull-up comes from an always-on supply. Analog mode must never be used on `PA4..PA7`, even at idle |

Decision:

- If rail-on reads `sat`: never pass `an` to `sel` or `leak`, and record in [led-protocol.md](led-protocol.md) that the node exceeds `VDDA`.
- If `PA4` or `PA5` reads `sat`, report the `TT_a` rating concern ([led-protocol.md](led-protocol.md#topology-hypothesis)). Do not change the contract: stock does the same.

### LED-2 `rail`: does `PA14` gate the only LED supply?

- **Question.** Separates H2 from H1/H3, and checks whether `PA14` is the only rail gate.
- **Command.** `nu toolkit/mod.nu fw probe ledtest rail power=usb --timeout 40sec --rawlines`. Hold 3000 ms, gap 1500 ms. Run it in a dim room.
- **Colors.** `PA8=OL` (red), `PA9=OZ`, `PA10=OZ`. All four selects share the same state.

| Step | Rail | Selects |
| --- | --- | --- |
| 1 | `PL` | `OZ` |
| 2 | `PL` | `OL` |
| 3 | `PL` | `PH` |
| 4 | `PH` | `OL` |
| 5 | `PH` | `OZ` |
| 6 | `PL` | `OL` |

Predictions:

| Hypothesis | Lit |
| --- | --- |
| H1/H3 with a P-FET | Step 4 only |
| H1 with a PNP | Step 4; step 3 may show `f` |
| H2 | Step 3; steps 2 and 4 dark |

Decision: if step 2 or step 6 shows any light, `PA14` is not the only gate, and the rail model in [led-protocol.md](led-protocol.md) is wrong.

### LED-3 `sel`: select polarity, per pin

- **Question.** Separates H1, H2, and H3 for each pin.
- **Command.** `nu toolkit/mod.nu fw probe ledtest sel power=usb --timeout 200sec --rawlines`. Hold 3000 ms, gap 1500 ms. Run it in a dim room.
- **Setup.** Rail `PH`. Colors `PA8=OL`, `PA9=OZ`, `PA10=OZ`.
- **Steps.** For each LED `k = 1..4`, the target select steps through `OZ`, `OL`, `PH`, `IN`, `[AN]`, `ID`, `OL` while the other three stay `OZ`. `AN` is included only with `an`. Labels look like `L2-PH`. That is 24 steps, or 28 with `an`.
- **Record.** Each LED for every step. All four, not only the target.

Predictions for the target LED (the others stay `-` throughout):

| Hypothesis | `OZ` | `OL` | `PH` | `IN` | `AN` | `ID` | `OL` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| H1 | `-` | `B` | `B`/`d` | `-` | `-`/`f` | `-`, or `d`/`B` if the pull-up is weaker than about 40 kΩ | `B` |
| H3 | `-` | `B` | `-` | `-` | `-` | `-`/`B` | `B` |
| H2 | `-` | `-` | `B` | `-` | `-` | `-` | `-` |

Decision:

- Any light in an `OZ` step, or a non-target LED lighting, refutes all three hypotheses. That blocks the contract until explained.
- Report any pin that differs from the others; `PA4`/`PA5` may behave differently from `PA6`/`PA7`.

### LED-4 `bright`: push-pull `HIGH` vs open-drain `LOW`

- **Question.** Is push-pull `HIGH` a full "on", or a marginal side effect? Does that depend on the LED color or on the supply?
- **Command.** `nu toolkit/mod.nu fw probe ledtest bright power=<p> --timeout 200sec --rawlines`. Hold 4000 ms, gap 1500 ms.
- **Setup.** Rail `PH`. LEDs are tested in pairs, `(L1, L2)` then `(L3, L4)`; the selects outside the pair stay `OZ`.
- **Steps.** For each color in R, G, B, W (active colors `OL`, others `OZ`), three steps:

  | Step | Left | Right |
  | --- | --- | --- |
  | a | `OL` | `OL` |
  | b | `OL` | `PH` |
  | c | `PH` | `OL` |

  That is 24 steps. Labels look like `P12-B-b left=OL right=PH`.
- **Record.** For each step, which side is brighter: `L`, `R`, `=`, or `one off`.
- **Power.** Run on `usb`, `usbbat`, and `bat` (`bright,loop,power=bat`).

Predictions:

| Hypothesis | Steps b and c |
| --- | --- |
| H1 with large headroom | `=` |
| H1 with marginal headroom | The `PH` side is dimmer, worst for B and W |
| H3 | The `PH` side is off |
| H2 | The `OL` side is off |

Decision: if `PH` is dimmer on `bat` than on `usb`, push-pull `HIGH` depends on the supply. Record that in [led-protocol.md](led-protocol.md) as a reason never to use it. The contract stays open-drain either way.

### LED-5 `leak`: color-pin leakage

- **Question.** Does a color pin driven push-pull `HIGH` let a selected LED glow?
- **Command.** `nu toolkit/mod.nu fw probe ledtest leak power=<p> --timeout 80sec --rawlines`. Hold 5000 ms, gap 2000 ms. Run in a dark room after a minute of eye adaptation, or film with a phone in night mode.
- **Setup.** Rail `PH`. All four selects `OL`.

| Step | `PA8` | `PA9` | `PA10` |
| --- | --- | --- | --- |
| 1 | `OZ` | `OZ` | `OZ` |
| 2 | `PH` | `PH` | `PH` |
| 3 | `IN` | `IN` | `IN` |
| 4 | `AN` (only with `an`) | `AN` | `AN` |
| 5 | `PH` | `OZ` | `OZ` |
| 6 | `OZ` | `PH` | `OZ` |
| 7 | `OZ` | `OZ` | `PH` |
| 8 | `OZ` | `OZ` | `OZ` |

Predictions:

| Hypothesis | Result |
| --- | --- |
| H1 with an LED rail at about 4.9 V or more | Faint red (`f`) on all four in steps 2 and 5; everything else dark |
| A lower rail, or H3 | Every step dark |

Decision:

- Glow in step 1 or step 8 contradicts the stock off state. Report it.
- Glow only in step 4 supports analog-mode clamping.
- In every case, [led-protocol.md](led-protocol.md) keeps the ban on push-pull color pins. This test only decides whether the ban is a safety issue or a cosmetic one.

### LED-6 `odmux`: the contract itself

- **Question.** Does the open-drain driver contract light every LED independently, with no ghosting? This is a regression check, not a discriminator.
- **Command.** `nu toolkit/mod.nu fw probe ledtest odmux power=<p> --timeout 40sec --rawlines`. Open-drain states only. 1 ms slots in contract order. Hold 4000 ms, gap 1500 ms.

| Frame | L1 | L2 | L3 | L4 |
| --- | --- | --- | --- | --- |
| 1 | R | G | B | W |
| 2 | W | B | G | R |
| 3 | R | off | off | off |
| 4 | off | off | off | B |
| 5 | off | off | off | off (mux still running) |

- **Pass.** Each LED shows exactly its listed color, with no ghost of another color, and frame 5 is fully dark.
- **Fail.** Note the frame and the LED.
- **Power.** Run on `usb`, `usbbat` and `bat`.

Decision: RMK may take an LED driver only after `odmux` passes on all three power sources.

## Bluetooth tests

Preconditions for every Bluetooth test:

- The prober image is flashed with `AT+BTSEND`, `AT+BTLISTEN`, and `AT+BTQ`. **Check first:** on 2026-12-01 `AT+BTSEND` dropped reply bytes ([bt-protocol.md](bt-protocol.md#observed-on-hardware-2026-12-01)). The prober now restarts reception at once after a UART error, which is the suspected cause; that build has not run on hardware, so pass `BT-0` before `BT-3..BT-7`.
- The nRF is running its stock firmware.
- Pair hosts under stock `MAIN` before flashing the prober. Bonds live in the nRF.

Hypotheses:

- **Disassembly model (`0xFA` / centivolts).** The spec in [bt-protocol.md](bt-protocol.md).
- **Alternative model (`0xFD` / millivolts).** Replies are framed with `FD`; `cmd 3` is a ping; `cmd 4` is the version query; battery is sent in millivolts.

Commands:

| Command | Effect |
| --- | --- |
| `AT+BTSEND=<hex>[,<listen_ms>]` | Sends up to 40 bytes verbatim, then listens for `listen_ms` (default 300). Prints `+BTRX: t=<us> hex=<bytes>` per received chunk (at most 32 bytes per line, `t` counted from the end of TX), `+BTERR: count=<n> last=<kind>` once after the window if any receive error occurred on a `USART` error, and `+BTDONE: n=<bytes>` at the end |
| `AT+BTLISTEN=<ms>` | Listens only |
| `AT+BTQ=<cmd>,<sub>[,<hexdata>]` | Builds an `FD` command frame and sends it; `<cmd>` and `<sub>` are hex like every other console number |

**BT-0 tooling check.** `nu toolkit/mod.nu fw probe btlisten 2000 --timeout 5sec --rawlines` must end with `+BTDONE` and print no `+BTERR`. An overrun means the RX path is broken; fix it before running anything else.

| Id | Command | Disassembly prediction | Refutes disassembly | Decision |
| --- | --- | --- | --- | --- |
| BT-1 version | `nu toolkit/mod.nu fw probe btsend FD03040300 300 --rawlines` | Exactly `FA 06 04 03 30 32 30 31` (`"0201"`, or four other hex chars), with the first byte well under 180 ms | Any reply starting with `FD`, or a sub byte before the characters | Confirms the `0xFA` RX sync and the `cmd 3` meaning. No reply at all means the nRF is asleep or off: retry after BT-2 and after a key press |
| BT-2 address | `nu toolkit/mod.nu fw probe btsend FD03040400 300 --rawlines`, then compare with the MAC the host shows (`bluetoothctl devices`) | `FA 08 04 04 a0..a5`, where `a5:a4:a3:a2:a1:a0` equals the host's MAC. For a random static address, the top two bits of `a5` are `11` | Four ASCII characters with `len 06` | Confirms the `cmd 4` meaning and LSB-first byte order |
| BT-3 paired mask | `nu toolkit/mod.nu fw probe btsend FD03040605 300`, then pair or unpair one slot and repeat | `FA 04 04 06 05 0m`, with `m <= 0x0F`, bit `i` = slot `i+1`, and the bit changes after pairing | Bits above 3, or any other layout | Confirms slot bit order |
| BT-4 battery unit | With a host connected over BLE, send in turn, about 5 s apart: `FD0504060601D6` (470), `FD0504060601C2` (450), `FD0504060601AE` (430), `FD050406060190` (400), `FD050406061194` (4500). Read the battery level the host shows after each | 100%, 15%, 5%, 0%, 100% | Millivolt model: 0%, 0%, 0%, 0%, 100% | Fixes the battery unit. If the host never updates, the result is inconclusive, not a refutation |
| BT-5 unsolicited traffic | `nu toolkit/mod.nu fw probe btlisten 30000 --timeout 35sec --rawlines`. During the window: enter pairing mode, connect a host, disconnect it, then leave it connected and idle | Frames `FA 04 04 06 {00\|01} xx` while advertising, `06 02 xx` on connect, `06 04 xx` on disconnect, possibly `06 06 xx`. All start with `FA` and have `len 04` | Any inbound frame starting with `FD` | Proves RX must drain continuously, and confirms the link-state codes |
| BT-6 RMK presence | Flash the fixed RMK image. Power-cycle it, then run `AT+BTSTAT`, which prints counters and the last 16 link events as `+BTLOG:` lines | `present=1`, `version=0201`, the address printed, every ack under 200 ms, and only `cmd 3/4` sent before `present=1` | Any other command sent before `present=1` | Validates the RMK link task |
| BT-7 keyboard frame | Connected over BLE with a text field focused: `nu toolkit/mod.nu fw probe btsend FD09010000040000000000 0`, then `nu toolkit/mod.nu fw probe btsend FD09010000000000000000 0` | The host types one `a` | - | Confirms the keyboard layout (`[mods=0x00, reserved=0x00, k0=0x04, 0..0]`). If nothing is typed, the nRF may need a presence handshake first: record that, and do not conclude yet |

Under the prober, the nRF may not advertise or connect until the STM32 sends the undecoded `cmd 0` or `cmd 1`. If BT-4, BT-5 or BT-7 cannot connect, report it and do not count it as a refutation.

## Pad bus tests (RMK image)

Preconditions:

- The fixed RMK image is flashed.
- `aseqdump -p <HHKB MIDI port>` is running (`aseqdump -l` lists the ports).
- Note-on events use notes 60..63 and CCs 16..19 for S-L, F-L, F-R and S-R.

| Id | Settles | Procedure | Bug present | Fixed |
| --- | --- | --- | --- | --- |
| CT-C1 | A watch outliving its lease leaves the pads dead | `AT+I2CLEASE=2500`. Within 1 s, `AT+I2CWATCH=PB9,PB8,0b,d,1000` (`T_op = 1231 ms`). Type nothing else. After `reason=lease_expired` and `OK`, wait 1 s, then touch each pad. Repeat with `AT+REGWATCH=PB9,PB8,0b,11,d,1000` (`T_op = 1235 ms`) | No MIDI until a new lease cycle | MIDI right after the watch's `OK` |
| CT-C2 | A shortened lease keeps the pads detached | `AT+I2CLEASE=30000`, then at once `AT+I2CLEASE=200`. Wait 1 s, then touch a pad. Note wall-clock times | No MIDI for about 30 s | MIDI within about 1 s |
| CT-C3 | A release during a lease leaves a stuck note | Hold S-R (`Note on 63`). Send `AT+I2CLEASE=3000`. Lift the finger, wait 4 s | No `Note off 63` ever | `Note off 63` at detach, or at re-attach at the latest |
| CT-C4 | A failed MIDI write corrupts note state | Hold F-L. Kill `aseqdump` and check that no client holds the port (`aconnect -l`). Lift. Restart `aseqdump`, then touch and release F-L | The first `Note off 61` is lost for good | `Note off 61` arrives on the next F-L frame or lease cycle |
| CT-C5 | `--autolease` expires before the watch ends | `nu toolkit/mod.nu fw probe --autolease --timeout 5sec i2cwatch PB9 PB8 0b d 1000 --rawlines` | Output ends with `+I2CWATCH: reason=lease_expired` | The host's newline stops the watch, with no `lease_expired` line, and the follow-up `AT+I2CLEASE=0` succeeds |

CT-C4 is weak evidence either way. It depends on whether ALSA keeps USB IN transfers queued when no client is listening.

## Pad firmware tests

CT-C7, CT-C8, and CT-C9 are host-only unit checks. CT-C6 needs a spare pad that runs the custom firmware with the stock bootloader intact. Never run it on a pad you cannot reflash.

| Id | Settles | Procedure | Pass |
| --- | --- | --- | --- |
| CT-C6 | TX FIFO refill, SCB register offsets, clock and pin init | First run `cargo test --manifest-path crates/hhkb-studio-re-tp/Cargo.toml --lib ezi2c_read_13_from_0x11` (see [cy8c4014-custom-fw.md](cy8c4014-custom-fw.md)). Then, on hardware: `AT+I2CLEASE=15000`, `AT+SCAN=PB9,PB8`, `AT+WRRD=PB9,PB8,<addr>,11,d` five times, `AT+WRRD=PB9,PB8,<addr>,05,2`, `AT+WRRD=PB9,PB8,<addr>,3f,1` twice, and `AT+REGWATCH=PB9,PB8,<addr>,11,d,20` while swiping | The address appears in the scan. 13 bytes come back and change with touches (`0x19` stays `0x00`). The frame sequence byte at `0x3F` increments. The pad ID reads correctly. The bus never sticks low |
| CT-C7 | `Reset` code generation | Build `crates/hhkb-studio-re-tp` for `thumbv6m-none-eabi` and disassemble `Reset` | It starts `cpsid i; ldr r0,=0x20000800; mov sp,r0; bl reset_rust`, with no push before `mov sp` |
| CT-C8 | First-touch median | `cargo test --manifest-path crates/hhkb-studio-re-tp/Cargo.toml --lib median3_first_touch_reports_position` | The first frame reports position 64 with event `0x09` |
| CT-C9 | Empty cyacd checksum | `printf '0A48119A0000\r\n' > /tmp/header-only.cyacd`, then `nu -c 'source toolkit/lib/cyacd.nu; cy-checksum 0x[]'`, `nu -c 'source toolkit/lib/cyacd.nu; parse /tmp/header-only.cyacd'`, and `nu -c 'source toolkit/lib/cyacd.nu; validate out/tp4.cyacd'` | Returns `0`; reports "no application rows found"; `tp4` still validates |

## Pad INT tests (stock pads)

These tests settle the `INT` model in [touchpad-protocol.md](touchpad-protocol.md), which the RMK wake-then-poll driver rests on. `CT-C10` Run A has been superseded by `CT-P2` below; `CT-C10` covers the RMK MIDI hold/release verification (Run C, already observed on 2026-12-01).

Steps for S-R (`PB0`, `0x0b`), with hold times read off a clock:

| Step | Action | Hold |
| --- | --- | --- |
| 1 | No touch | 3 s |
| 2 | One finger mid-strip, then perfectly still | 5 s |
| 3 | Lift | 2 s |
| 4 | One swipe end to end | about 1 s |
| 5 | One finger at the very end of the strip, still | 5 s |
| 6 | Lift | 2 s |
| 7 | Two fingers, one near each end, still | 5 s |
| 8 | Lift | 2 s |

### CT-C10 RMK still-hold MIDI verification

- **Settles.** That the RMK wake-then-poll driver holds the note through a still hold and emits `Note off` on lift. (See `CT-P2` below for the unread `INT` pulse-train test.)
- **Procedure.** Flash the RMK image with `aseqdump` running (see Pad bus tests above), play Steps 1 to 8 on S-R, and save output to `captures/touchpads/hold-midi.txt`.
- **Pass.** One `Note on 63` per touch, no `Note off 63` during any hold, and one `Note off 63` at each lift within one poll (10 ms) after the pad reports the lift.

## Pad bus and jam tests (stock pads)

These tests check the pad firmware behavior in [touchpad-protocol.md](touchpad-protocol.md): how a pad behaves on the bus while asleep, how `INT` is released, and what held `SCL` low on 2026-12-01. They are ordered by value. Preconditions: no logic analyzer, pads stay in the case, no key switches or pointing stick fitted.

**Safety rule for every pad bus test.** Current prober bit-bang commands (`AT+SCAN`, `AT+READ`, `AT+WRRD`, `AT+REGWATCH`, `AT+I2CWATCH`) wait up to 1 s per clock (`STRETCH_LIMIT` in `crates/hhkb-studio-re-board/src/i2c.rs`; see [i2c-lease.md](i2c-lease.md)). Still avoid `AT+SCAN` while all four pads are asleep (`1450 ms` `T_op` can be exceeded by four sequential stretches), and keep a finger resting on the pad during continuous watches so it stays in power state 1.

**Jam recovery.** Any test marked "can jam the bus" may leave `SCL` held low by a pad until power is removed. Recovery is to unplug USB for 5 seconds with no batteries fitted. Before unplugging, run CT-P1 first: a jam is evidence.

Hypotheses for the jam:

- **J-SCB.** A transfer cut off mid-way leaves the pad's SCB mid-transaction; the pad then enters deep sleep without stopping the SCB clock, and the SCB locks `SCL` after wake (the lock-up the SCB datasheet 002-20171 warns about). The pad CPU keeps running.
- **J-6.** The pad is in power state 6 (no wake source) and stretches its own address forever. The pad CPU is stopped.
- **J-F.** The pad CPU sits in the fault loop at `0x306c` with the WDT reset disabled. The pad CPU is stopped.

### New console commands needed (optional / unbuilt)

Four tests below (`CT-P4`, `CT-P6`, `CT-P7`, and optional `CT-P8`; `CT-P6` was already run using existing register reads) use commands the prober does not implement yet. Each command takes `AT+I2CLEASE`, checks that both lines idle high before starting, uses **hex** for `<addr>` and `<value>` and **decimal** for `<max_ms>`, `<count>`, `<gap_ms>`, and `<after_us>`, and leaves `PB8`/`PB9` as inputs when it returns or aborts.

| Command | Exact behavior & `T_op` | Used by |
| --- | --- | --- |
| `AT+STRETCH=<sda>,<scl>,<addr>,<max_ms>,<count>,<gap_ms>` | Bit-bang START and `<addr>` (hex) with write bit at ~50 kHz. Wait up to `<max_ms>` (dec, 50..2000) for `SCL` high after each release; sample ACK only with `SCL` high; then STOP (no data byte). `bit` index is `0..7` for address+R/W bits, `8` for ACK. `T_op` per attempt = `<max_ms> + 20 ms`. Repeat `<count>` (1..500) with `<gap_ms>` (20..5000). Prints `+STRETCH: n=<i> addr=<a> ack=<0\|1> stretch_us=<n> bit=<0..8> stuck=<0\|1>` | CT-P4, CT-P6 |
| `AT+PADPOWER=<sda>,<scl>,<addr>,<value>` | Writes `[0x07, <value>]` (`<value>` hex: `1`, `2`, `3`, or `5` only; others refused), never-abandon 1000 ms per-clock limit, waits 300 ms, reads `reg 0x07` back. `T_op = 2500 ms`. Prints `+PADPOWER: addr=<a> wrote=<v> ack=<0\|1> stretch_us=<n> readback=<r\|none>` | CT-P7 |
| `AT+ABANDON=<sda>,<scl>,<addr>,<mode>,<after_us>,<count>,<gap_ms>` | Optional jam reproducer (defer unless a real jam recurs). `mode=bb`: bit-bang START and address, release both lines without STOP after `<after_us>` (dec). (`mode=hw` requires wiring hardware `I2C1` into `prober`.) `T_op` per attempt = `(<after_us> / 1000) + <gap_ms> + 50 ms`. Prints `+ABANDON: n=<i> scl_low_ms=<n> sda_low_ms=<n>` or `+ABANDON: jam n=<i>` | CT-P8 (optional) |

### CT-P1 jam triage (only while a jam is present)

- **Settles.** J-SCB against J-6 and J-F, and which pad is involved if its CPU is stopped.
- **Firmware.** Prober image; `AT+WATCH` only. Nothing new.
- **Procedure.** When `SCL` is found stuck low (any image), do not unplug yet. Flash or reset into the prober if needed (this does not clear a jam). Run `mkdir captures/touchpads; nu toolkit/mod.nu fw probe watch PB0 PB1 PB2 PB3 PB8 PB9 --timeout 90sec --rawlines | save captures/touchpads/jam-triage.txt`. During the watch, note the initial levels of `PB8` and `PB9`, then slowly swipe each pad in turn, end to end, about 2 s per swipe, three times each, in the order S-R, F-R, F-L, S-L, saying the pad name aloud or noting the time. Then unplug USB for 5 s to recover.
- **Predictions.**

  | Hypothesis | `PB8` / `PB9` | `INT` during swipes |
  | --- | --- | --- |
  | J-SCB | `PB8` low throughout; `PB9` either level | All four pads pulse, each as a train of short lows (the unread retrigger loop) |
  | J-6 or J-F | `PB8` low throughout | Three pads pulse; one pad never does: that is the jammed pad |

- **Risk.** None beyond the jam already present.
- **Decision.** All four pulsing supports J-SCB: keep the INT-gated driver and the never-abandon rule, and plan the SCB-clock workaround for custom pad firmware. One silent pad supports J-6 or J-F: record which pad, and look for any write path that could reach `reg 0x07`.

### CT-P2 still finger, unread and read

- **Settles.** The `INT` release model: release on any STOP to the pad, otherwise after about one scan pass with the event discarded and re-detected.
- **Firmware.** Run A: prober, `AT+WATCH=PB0` (no bus traffic). Run B: RMK image with `AT+PADSTAT` and `aseqdump`.
- **Procedure.** Use the Steps 1 to 8 table on S-R from `CT-C10` above. Run A: `mkdir captures/touchpads; nu toolkit/mod.nu fw probe watch PB0 --timeout 40sec --rawlines | save captures/touchpads/hold-int.txt`, play Steps 1 to 8, and count `+EDGE ... val=0` per step. Run B: send `AT+PADSTAT` before the run and after each step, and save the `aseqdump` output.
- **Predictions.** Run A: from about 50-75 ms after the finger lands, a continuous train of `INT` lows for the whole of every still hold (steps 2, 5, and 7), periods about 26 ms or 34 ms, low widths 7-9 ms, stopping within about 30 ms of lift. Step 4 looks the same. Run B: `wake_sr` grows by a few per touch (touchdown, possibly release), not by about 30 per second; `read_ok` grows by about 100 per second while touched; one `Note on 63` per touch and one `Note off 63` per lift. If Run A shows a few edges and then silence during a still hold, the release-on-countdown reading (`0x3988..0x39ae`) is wrong.
- **Risk.** Run A none. Run B low: RMK reads only pads that raised `INT` and stops 200 ms after release, well inside the pad's ~1 s awake window.
- **Decision.** If confirmed, update [touchpad-protocol.md](touchpad-protocol.md) from `(read)` to `(observed)` and keep the wake-then-poll driver as is.

### CT-P3 shortest touch that wakes a pad

- **Settles.** That a sleeping pad scans once per WDT wake and needs 3 consecutive scans plus about 30 ms before it publishes (quick taps give no `INT`).
- **Firmware.** Prober, `AT+WATCH=PB0`. Nothing new.
- **Procedure.** On S-R. Light sleep: lift, wait 5 to 30 s with no bus traffic. Deep sleep: wait more than 70 s. Active: touch, lift, then within 0.5 s do the test press. In each state make 10 presses of about 0.15, 0.3, 0.5 and 0.8 s (count with a metronome or a phone stopwatch), returning to the target state before each press. Log which presses give an `INT` edge.
- **Predictions.** Active: every press of 0.1 s or more gives `INT`. Light sleep: 0.15 s never, 0.3 s sometimes, 0.5 s and above always. Deep sleep: 0.3 s never, 0.5 s sometimes, 0.8 s always.
- **Risk.** None (no bus traffic).
- **Decision.** Record the measured thresholds in touchpad-protocol.md and size any "tap" feature accordingly; if light-sleep 0.15 s presses do give `INT`, the 3-scan debounce reading is wrong.

### CT-P4 how long a sleeping pad stretches its address

- **Settles.** That a sleeping pad stretches `SCL` (not NACK) from its address until its next WDT wake, bounded by one wake period, and that the "NACK" in the `sr-0b.yml` capture was the console's former 10 ms wait running out (it now waits 1 s).
- **Firmware.** Prober with the new `AT+STRETCH`.
- **Procedure.** Leave all pads untouched for 10 s (state 2). `AT+I2CLEASE=120000`, then `AT+STRETCH=PB9,PB8,0b,1000,200,37` (37 ms gap so attempts fall at varying phases of the wake cycle). Save as `captures/touchpads/stretch-state2.txt`. Repeat after 90 s untouched (state 3) as `stretch-state3.txt`. Do not touch the pad during the run.
- **Predictions.** Every attempt `ack=1` and `stuck=0`. `stretch_us` at the address ACK bit, spread roughly evenly from near 0 to about 112,000 in state 2 and about 179,000 in state 3, never more than about 5% above those. A `stretch_us` above 300,000 or any `stuck=1` contradicts the bounded-stretch reading.
- **Risk.** Low to medium, can jam the bus: the command addresses a sleeping pad, as stock does at every boot, but never abandons. The J-SCB mechanism needs a cut-off transfer, which this command does not produce. Recovery: unplug USB for 5 s.
- **Decision.** Confirmed: driver rule 2 (at least 600 ms if a sleeping pad must be addressed) stands, and the "asleep pad NACKs" note becomes `(observed)` as an artifact of the bit-bang master. Any `ack=0`: the pad also NACKs sometimes; find out when before any driver addresses sleeping pads.

### CT-P5 register survey of all four pads (finger resting)

- **Settles.** The image-to-address mapping for `0x09`/`0x0a`, the per-pad defaults, the version field, and that a touched pad reports power state 1.
- **Firmware.** Prober, existing `AT+WRRD`. Nothing new.
- **Procedure.** For each pad in turn: rest one finger still on the pad, wait 1 s, then with the other hand send `AT+I2CLEASE=3000` and `AT+WRRD=PB9,PB8,<addr>,00,20`. Keep the finger on the pad until `OK`. Repeat three times per pad. Save as `captures/touchpads/regs-all.txt`.
- **Predictions.**

  | Reg | `0x08` (S-L) | `0x09` (F-L) | `0x0a` (F-R) | `0x0b` (S-R) |
  | --- | --- | --- | --- | --- |
  | `0x01..0x02` | `40 00` | `40 00` | `40 00` | `40 00` |
  | `0x03` | `02` | `02` | `02` | `02` |
  | `0x05..0x06` | `00 12` | `00 22` | `00 32` | `00 42` |
  | `0x07` | `01` | `01` | `01` | `01` |
  | `0x08` | `18` | `23` | `23` | `18` |
  | `0x09` | `3C` | `3C` | `3C` | `3C` |
  | `0x0A..0x0B` | `01 00` | `01 00` | `01 00` | `01 00` |
  | `0x11` | `01` | `01` | `01` | `01` |
  | `0x19` | `00` | `00` | `00` | `00` |

  Register `0x00` holds whatever the last stock boot wrote (not predicted). A different value in `0x09` would mean stock changed it by keycode before the reflash.
- **Risk.** Low if the finger stays on the pad for the whole command; the pad then never sleeps. If a read times out, lift nothing, wait 1 s and retry; if `SCL` stays low, run CT-P1.
- **Decision.** `0x22` on `0x09` and `0x32` on `0x0a` confirm `tp2`/`tp3`; mark the table in touchpad-protocol.md observed.

### CT-P6 light-to-deep sleep timeout

- **Settles.** `reg 0x09` counts state-2 wakes: deep sleep after `60 × 8 = 480` wakes, about 54 s after the pad went to light sleep.
- **Firmware.** Prober with `AT+STRETCH` (a single attempt reveals the state through its stretch bound, without reading a register).
- **Procedure.** Send `AT+I2CLEASE=300000` (5 min, covering the 218 s of waits). Touch S-R, lift, start a stopwatch. At 40 s send `AT+STRETCH=PB9,PB8,0b,1000,20,113` (a 113 ms gap, so the 20 attempts fall at different phases of the wake cycle). Repeat the whole sequence (touch, lift, wait) for 50, 58, and 70 s. Record the largest `stretch_us` of each batch.
- **Predictions.** Largest `stretch_us` about 105,000-112,000 at 40 and 50 s, about 170,000-179,000 at 58 and 70 s. The switch lies between about 53 and 57 s after lift (1 s of active state plus 480 wakes of about 111.6 ms).
- **Risk.** As CT-P4: low to medium, can jam the bus. Recovery: unplug USB for 5 s.
- **Decision.** Record the measured timeout in [touchpad-protocol.md](touchpad-protocol.md); if the switch happens near 60 s instead, `reg 0x09` is in seconds after all.

### CT-P7 writing the power state

- **Settles.** That `reg 0x07 = 1` keeps a pad awake only about 1 s, that `3` sends it straight to deep sleep, that `5` retunes and lands in `2`, and that a write is applied only at the end of a scan pass.
- **Firmware.** Prober with `AT+PADPOWER` (and `AT+STRETCH` to read the state back cheaply).
- **Procedure.** On S-R, untouched for 10 s, start with `AT+I2CLEASE=120000`. (a) `AT+PADPOWER=PB9,PB8,0b,3`; 30 s later, `AT+STRETCH=PB9,PB8,0b,1000,20,113`. (b) `AT+PADPOWER=PB9,PB8,0b,1`, then immediately `AT+STRETCH=PB9,PB8,0b,1000,40,50`. (c) `AT+PADPOWER=PB9,PB8,0b,5`, then `AT+STRETCH` as in (b). After (c), check with `AT+WATCH=PB0` that a slow swipe still gives `INT`.
- **Predictions.** (a) `readback=3` and stretches up to about 179,000 µs. (b) `readback=1`; stretches near 0 for about the first second, then up to about 112,000 µs. (c) `readback=2` (possibly after a delay while the pad retunes); stretches up to about 112,000 µs; swipes still give `INT`.
- **Risk.** Medium, can jam the bus: it writes to a pad that may be asleep (stock does the same on suspend and resume). The command refuses the dangerous values `0`, `4`, `6`, and `7+`. Recovery: unplug USB for 5 s; a pad left in state 3 by (a) returns to normal on the next touch.
- **Decision.** Confirmed: record that `reg 0x07` cannot be used to keep a stock pad awake (only `7+` would, at higher power). If `readback` differs from the value written by more than the documented transitions, the phase-4 apply logic is misread.

### CT-P8 deliberate abandoned transfers (optional jam reproducer)

- **Settles.** Whether abandoned transfers on a sleeping pad cause the permanent `SCL` low, and with CT-P1 which mechanism.
- **Firmware.** Prober with `AT+ABANDON`.
- **Procedure.** Run only if a bus jam recurs and after CT-P1, CT-P4, and CT-P5, with batteries out and the USB cable within reach. Pads untouched for 10 s. `AT+I2CLEASE=600000`, then `AT+ABANDON=PB9,PB8,0b,bb,5000,500,200`. If no jam after 500 attempts, repeat with `after_us=1000`. On `+ABANDON: jam`, run CT-P1 at once, then recover.
- **Predictions.** J-SCB: a jam within some hundreds of attempts, and in CT-P1 all four pads still pulse `INT`. Short `sda_low_ms` episodes (an `SDA` hang until the pad's next wake, about 0-112 ms) are expected in any case and are not a jam.
- **Risk.** High: designed to jam the bus. Recovery: unplug USB for 5 s with no batteries. No known lasting effect: the pad keeps no state across power-off.
- **Decision.** A jam with all four pads alive confirms J-SCB: mark it `(observed)` and make the never-abandon rule permanent in every driver. No jam in about 2,000 attempts: the jam needs another ingredient (several pads, bus contention, or a specific timing); note it and keep the rule anyway.

### CT-P9 pad supply (requires multimeter, case open)

- **Settles.** Whether the pad supply is always on and which connector contact carries it, which decides whether any firmware could ever power-cycle a pad.
- **Firmware.** Prober (leaves `PA13` in its reset state) and, if available, a short stock session.
- **Procedure.** With the case open and the keyboard on USB: measure each signal contact of one pad connector (contacts 1, 3, 4, 7) to ground; measure `PA13` at test pad `T15`. Repeat under stock if possible.
- **Predictions.** Contact 1 at the logic supply (about 3.3 V) under both images, `PA13` high under the prober and low under stock, contacts 3, 4, and 7 high at idle. If contact 1 follows `PA13`, the pads are switched by it after all and the `PA13` reasoning in [hardware.md](hardware.md) is wrong.
- **Risk.** Low: a slipped probe can short adjacent contacts; use a sharp probe on one contact at a time.
- **Decision.** Record the contact map in [hardware.md](hardware.md) and mark the pad-supply question settled.
