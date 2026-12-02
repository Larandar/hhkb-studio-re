# Pad I2C bus lease

This lease lets the diagnostic AT console borrow the gesture pads' I2C bus from RMK without ever colliding mid-transaction. It lives in `crates/hhkb-studio-re-board/src/lease.rs` and guards the I2C commands in `crates/hhkb-studio-re-board/src/i2c.rs`.

## Problem

Once the AT console shares a single image with RMK, RMK polls the gesture pads over I2C when touched. The console still needs raw bus access for `AT+SCAN`, `AT+READ`, `AT+WRRD`, `AT+I2CWATCH`, `AT+REGWATCH`, and the pad-bootloader commands, without colliding mid-transaction. If the host tool crashes or the USB cable drops mid-session, the keyboard must not stay stuck without its pads. (`AT+WRITE` is intentionally unimplemented; see [firmware.md](firmware.md).)

## Design

The lease is a single expiration tick deadline rather than a held mutex. When the deadline passes, the bus goes back to RMK on its own. You do not need to unlock it explicitly.

## Console commands

| Command | Behavior |
| --- | --- |
| `AT+I2CLEASE=<ms>` (`ms > 0`, decimal) | Sets or extends the lease to `now + ms`, waits for RMK's detach ack, then replies `+LEASE: granted_ms=<n>` and `OK`. |
| `AT+I2CLEASE=0` | Releases the bus at once so RMK re-attaches. Replies `+LEASE: granted_ms=0` and `OK`. |
| `AT+SCAN`, `AT+READ`, `AT+WRRD`, `AT+I2CWATCH`, `AT+REGWATCH` | Run only if at least `T_op` remains on the lease; otherwise refuse without touching SDA or SCL. |

## The `T_op` rule

Every bus command declares a worst-case runtime `T_op` and checks the lease before driving the pins:

- **No lease (`remaining == 0`).** Returns `ERROR: no I2C lease (AT+I2CLEASE=<ms> first)`.
- **Lease too short (`remaining < T_op`).** Emits `+LEASE: need_ms=<T_op> have_ms=<rem>` followed by `ERROR: lease too short`.
- **Enough time left (`remaining >= T_op`).** Runs inside `with_timeout(T_op, ...)`. Each clock waits out a stretching pad for up to 1 s (`STRETCH_LIMIT`). If the command still overruns `T_op`, `Bus::finish()` waits for `SCL` (note: up to another 1 s if `SCL` is still stretched, so `T_op` is the transfer timeout rather than a strict wall-clock ceiling), sends STOP, replies `ERROR: bus timeout`, and releases the bus. If `STRETCH_LIMIT` expires on a single clock the transfer stops there: both lines are released and the command ends with `ERROR: bus timeout` when `T_op` runs out. `Bus::finish()` also clocks a device that still drives `SDA` through the rest of its byte (up to nine clocks) before STOP.

The deadline alone does not keep RMK off the pins. Two cases slip past it:

- `AT+I2CWATCH` and `AT+REGWATCH` check the lease only between polls and can sleep past the deadline.
- One-shot commands spend about 2 ms on the idle check before their `T_op` timeout starts.

A console-busy interlock closes this gap: a console bus command sets a busy flag right after its lease check, clears it only after `PB8`/`PB9` return to Hi-Z (via a drop guard), and RMK waits for both the flag and the deadline before re-attaching. Changing the deadline wakes RMK's pad task whether the lease grew or shrank (`CT-C1`, `CT-C2` in [counter-test-protocol.md](counter-test-protocol.md)).

Current budgets in `crates/hhkb-studio-re-board/src/i2c.rs` and `crates/hhkb-studio-re-prober/src/padboot.rs`:

| Command | `T_op` |
| --- | --- |
| `AT+SCAN` | 5050 ms for 112 addresses (`0x08..0x77`): 250 ms plus one stretch budget for each of the four pads |
| `AT+READ=...,<n>`, `AT+I2CWATCH` | `1205 + 2 * n` ms |
| `AT+WRRD=...,<n>`, `AT+REGWATCH` | `1209 + 2 * n` ms |
| `AT+PADID`, `AT+PADBLVERIFY`, `AT+PADBLSIZE`, `AT+PADBLCSUM`, `AT+PADBLMETA`, `AT+PADBLEXIT` | 1500 ms |
| `AT+PADBLPROG` | 2000 ms |
| `AT+PADBLENTER` | 4000 ms |

Each budget includes 1200 ms for one full clock stretch. A console call through the toolkit takes one to two seconds, so take leases of 10 s or more.

## Handoff in the composite image

In `hhkb-studio-re-rmk`, the console and RMK share one firmware:

- RMK's pad task checks `lease::is_leased()` before each pad transfer. When leased, it finishes any active transfer, tri-states SDA and SCL, signals a detach ack, and waits until the deadline passes.
- `AT+I2CLEASE` blocks on that detach signal for up to `DETACH_TIMEOUT` (900 ms in `lease.rs`, above the pad task's longest transfer) before replying `OK`. A lease shorter than that wait which runs out first is refused with `ERROR: lease ran out before the pad task released the bus (use 1000 ms or more)`. If RMK does not detach within that time, `AT+I2CLEASE` returns `ERROR: pad task did not detach`.
- Read-only queries (`AT+PADSTAT`, `AT+PADZONE`) read RMK's cached pad state and need no lease.

Standalone `hhkb-studio-re-prober` has no RMK pad task to detach, so taking a lease detaches nothing while still running the same `T_op` check and timeout path.
