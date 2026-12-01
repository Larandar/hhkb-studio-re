# Pad I2C bus lease

This lease lets the diagnostic AT console borrow the gesture pads' I2C bus from RMK without ever colliding mid-transaction. It lives in `crates/hhkb-studio-re-board/src/lease.rs` and guards the I2C commands in `crates/hhkb-studio-re-board/src/i2c.rs`.

## Problem

Once the AT console shares a single image with RMK, RMK polls the gesture pads continuously over I2C. The console still needs raw bus access for `AT+SCAN`, `AT+READ`, and `AT+WRITE`, but it must never talk over an in-flight RMK transaction. And if the host tool crashes or the USB cable drops mid-session, the keyboard cannot stay stuck without its pads.

## Design

The lease is a single expiration tick deadline rather than a held mutex. When the deadline passes, the bus goes back to RMK on its own. No explicit unlock is required.

## Console commands

| Command | Behavior |
| --- | --- |
| `AT+I2CLEASE=<ms>` (`ms > 0`, decimal) | Sets or extends the lease to `now + ms`, waits for RMK's detach ack, then replies `+LEASE: granted_ms=<n>` and `OK`. |
| `AT+I2CLEASE=0` | Releases the bus at once so RMK re-attaches. Replies `+LEASE: granted_ms=0` and `OK`. |
| `AT+SCAN`, `AT+READ`, `AT+WRITE` | Run only if at least `T_op` remains on the lease; otherwise refuse without touching SDA or SCL. |

## The `T_op` rule

Every bus command declares a worst-case runtime `T_op` and checks the lease before driving the pins:

- **No lease (`remaining == 0`).** Returns `ERROR: no I2C lease (AT+I2CLEASE=<ms> first)`.
- **Lease too short (`remaining < T_op`).** Emits `+LEASE: need_ms=<T_op> have_ms=<rem>` followed by `ERROR: lease too short`.
- **Enough time left (`remaining >= T_op`).** Runs inside `with_timeout(T_op, ...)`. If a pad stalls past `T_op` with clock stretching, the command aborts with `ERROR: bus timeout` and releases the bus.

`T_op` acts as both the entry check and the hard abort deadline. A command never starts work it cannot finish before the lease expires, so RMK can never wake up in the middle of a transfer.

Current budgets are conservative defaults until tuned on hardware:

| Command | `T_op` |
| --- | --- |
| `AT+SCAN` | 250 ms for 112 addresses (`0x08..0x77`) |
| `AT+READ=...,<n>` | `5 + 2 * n` ms |

## Handoff in the composite image

When the console and RMK share one firmware:

- RMK's pad task checks `lease::is_leased()` on every loop. When leased, it finishes any active transfer, tri-states SDA and SCL, signals a detach ack, and waits until the deadline passes.
- `AT+I2CLEASE` blocks on that detach signal before replying `OK`, so both tasks never drive the pins at the same time.
- Read-only queries like `AT+PAD?` read RMK's cached pad state and need no lease.

Standalone `hhkb-studio-re-prober` has no RMK pad task to detach, so taking a lease detaches nothing. The `T_op` check and timeout still run the same way, which tests the whole lease path before the composite image exists.
