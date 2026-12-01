//! Pad-I2C bus lease: a deadline the console holds to take the gesture-pad
//! bus from a running keyboard for a bounded window. See `../../../docs/i2c-lease.md`.
//!
//! It is a deadline, not a held lock, so it is self-healing: the bus returns to
//! the keyboard when the deadline passes even if the console stops talking. The
//! keyboard's pad task observes [`is_leased`] and detaches; every bus command
//! calls [`require`] first and never starts work it cannot finish in the lease.

use core::cell::Cell;

use cortex_m::interrupt::{Mutex, free};
use embassy_time::{Duration, Instant};

// Cortex-M4 has no native 64-bit atomic, so the tick deadline lives behind the
// same interrupt-free critical section the GPIO code uses. 0 = no lease held.
static UNTIL_TICK: Mutex<Cell<u64>> = Mutex::new(Cell::new(0));

/// Acquire or extend the lease for `ms` from now; `ms == 0` releases now.
/// Returns the window remaining after the change.
pub fn acquire(ms: u32) -> Duration {
    let until = if ms == 0 {
        0
    } else {
        (Instant::now() + Duration::from_millis(ms as u64)).as_ticks()
    };
    free(|cs| UNTIL_TICK.borrow(cs).set(until));
    remaining()
}

/// Release the lease immediately (the keyboard re-attaches).
pub fn release() {
    free(|cs| UNTIL_TICK.borrow(cs).set(0));
}

/// Time left on the lease; zero when none is held or it has expired.
pub fn remaining() -> Duration {
    let until = free(|cs| UNTIL_TICK.borrow(cs).get());
    let now = Instant::now().as_ticks();
    Duration::from_ticks(until.saturating_sub(now))
}

/// True while the console holds the bus. The keyboard's pad task must detach.
pub fn is_leased() -> bool {
    remaining().as_ticks() > 0
}

/// Why a bus command may not run: the lease does not cover its worst case.
pub enum Denied {
    /// No lease is held at all.
    NoLease,
    /// A lease is held but shorter than the operation needs.
    TooShort { need: Duration, have: Duration },
}

/// Require that the lease fully covers an operation whose worst case is `t_op`.
/// A bus command calls this before touching the bus.
pub fn require(t_op: Duration) -> Result<(), Denied> {
    let rem = remaining();
    if rem.as_ticks() == 0 {
        Err(Denied::NoLease)
    } else if rem < t_op {
        Err(Denied::TooShort {
            need: t_op,
            have: rem,
        })
    } else {
        Ok(())
    }
}
