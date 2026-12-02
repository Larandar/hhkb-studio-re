//! Pad-I2C bus lease: a deadline the console holds to take the gesture-pad
//! bus from a running keyboard for a bounded window. See `../../../docs/i2c-lease.md`.
//!
//! It is a deadline, not a held lock, so it is self-healing: the bus returns to
//! the keyboard when the deadline passes even if the console stops talking. The
//! keyboard's pad task registers itself with [`register_owner`], observes
//! [`is_leased`] / [`wait_for_lease`], drops `I2C1` so `PB8`/`PB9` return to
//! Hi-Z, and calls [`mark_detached`]. `AT+I2CLEASE` calls [`acquire_and_wait`]
//! so it never replies `OK` until the pad task has detached.
//!
//! Standalone `hhkb-studio-re-prober` never calls [`register_owner`], so
//! [`acquire_and_wait`] returns immediately without blocking.
//!
//! Console-busy interlock: the deadline alone does not keep the keyboard off
//! the pins, because a watch can sleep past it. A bus command takes a
//! [`ConsoleBusy`] guard via [`console_busy_guard`] right after its lease check
//! and holds it for the whole command. While `console_busy` is set,
//! [`try_reattach`] refuses, so RMK cannot re-attach `I2C1` even after the
//! deadline has passed. The command must drive `PB8`/`PB9` back to analog
//! before the guard drops, so the guard's `Drop` runs last. Dropping the guard
//! calls [`console_exit`], which wakes the pad task parked in
//! [`wait_until_released`] through `release_waker`. Every change to
//! `until_tick` or `console_busy` wakes that waker, so the pad task
//! re-evaluates within one poll.

use core::cell::RefCell;
use core::future::poll_fn;
use core::task::{Poll, Waker};

use cortex_m::interrupt::{Mutex, free};
use embassy_futures::select::select;
use embassy_time::{Duration, Instant, Timer, with_timeout};

/// Maximum time `AT+I2CLEASE` waits for a registered bus owner to finish any
/// in-flight I2C transfer and tri-state `PB8`/`PB9`.
/// Above the owner's longest single transfer (700 ms in the RMK pad task).
const DETACH_TIMEOUT: Duration = Duration::from_millis(900);

struct LeaseState {
    /// Deadline in embassy-time ticks; 0 = no lease held.
    until_tick: u64,
    /// True once a firmware task (RMK touchpad driver) owns `I2C1`.
    owner_registered: bool,
    /// True while the registered owner has dropped `I2C1` (pins Hi-Z).
    owner_detached: bool,
    /// Wakes the bus owner when a lease is requested while it is idle on EXTI.
    lease_waker: Option<Waker>,
    /// Wakes `AT+I2CLEASE` when the bus owner acknowledges detach.
    detach_waker: Option<Waker>,
    /// Wakes the detached bus owner when the lease changes or a console bus
    /// command starts or ends.
    release_waker: Option<Waker>,
    /// True while a console bus command holds the pins (see [`ConsoleBusy`]).
    console_busy: bool,
}

impl LeaseState {
    const fn new() -> Self {
        Self {
            until_tick: 0,
            owner_registered: false,
            owner_detached: false,
            lease_waker: None,
            detach_waker: None,
            release_waker: None,
            console_busy: false,
        }
    }

    fn is_active_at(&self, now_ticks: u64) -> bool {
        self.until_tick > now_ticks
    }
}

// Cortex-M4 has no native 64-bit atomic, so the tick deadline and handshake
// state live behind the same interrupt-free critical section the GPIO code uses.
static STATE: Mutex<RefCell<LeaseState>> = Mutex::new(RefCell::new(LeaseState::new()));

/// Register the firmware's pad-I2C owner task (e.g. RMK's touchpad driver).
///
/// Once registered, [`acquire_and_wait`] waits for [`mark_detached`] before
/// granting the bus to the console.
pub fn register_owner() {
    free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.owner_registered = true;
        s.owner_detached = false;
    });
}

/// True once a bus owner task has registered (the RMK image).
pub fn has_owner() -> bool {
    free(|cs| STATE.borrow(cs).borrow().owner_registered)
}

/// Acquire or extend the lease for `ms` from now; `ms == 0` releases now.
/// Returns the window remaining after the change.
pub fn acquire(ms: u32) -> Duration {
    let until = if ms == 0 {
        0
    } else {
        (Instant::now() + Duration::from_millis(ms as u64)).as_ticks()
    };
    let (lease_waker, release_waker) = free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.until_tick = until;
        (s.lease_waker.take(), s.release_waker.take())
    });
    if let Some(w) = lease_waker {
        w.wake();
    }
    if let Some(w) = release_waker {
        w.wake();
    }
    remaining()
}

/// Acquire or extend the lease for `ms` and, when a bus owner is registered and
/// still attached, wait until it has dropped `I2C1` and called [`mark_detached`].
///
/// Returns an error (and releases the lease) if the owner has not detached
/// when the wait ends: after [`DETACH_TIMEOUT`], or after `ms` for a shorter
/// lease, which then ran out before the owner looked at it. `Ok` always means
/// the owner has detached. For `ms == 0` or standalone prober (no registered
/// owner), returns immediately.
pub async fn acquire_and_wait(ms: u32) -> Result<Duration, &'static str> {
    let rem = acquire(ms);
    if ms == 0 {
        return Ok(rem);
    }
    // A lease shorter than the owner's longest transfer can run out before
    // the owner looks at it. That is an expired lease, not a stuck owner,
    // and is reported as such; it is still a refusal.
    let wait = DETACH_TIMEOUT.min(Duration::from_millis(ms as u64));
    if with_timeout(wait, wait_detached()).await.is_err() {
        release();
        return Err(match wait < DETACH_TIMEOUT {
            true => "lease ran out before the pad task released the bus (use 1000 ms or more)",
            false => "pad task did not detach",
        });
    }
    Ok(remaining())
}

async fn wait_detached() {
    poll_fn(|cx| {
        free(|cs| {
            let mut s = STATE.borrow(cs).borrow_mut();
            if !s.owner_registered || s.owner_detached {
                Poll::Ready(())
            } else {
                s.detach_waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
    })
    .await;
}

/// Wait until a lease is active (called by the pad task alongside EXTI waits so
/// an idle pad task wakes immediately when `AT+I2CLEASE=<ms>` is issued).
pub async fn wait_for_lease() {
    poll_fn(|cx| {
        let now = Instant::now().as_ticks();
        free(|cs| {
            let mut s = STATE.borrow(cs).borrow_mut();
            if s.is_active_at(now) {
                Poll::Ready(())
            } else {
                s.lease_waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
    })
    .await;
}

/// Signal that the bus owner has finished any active transfer and dropped `I2C1`
/// (returning `PB8`/`PB9` to Hi-Z), unblocking `AT+I2CLEASE`.
pub fn mark_detached() {
    let waker = free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.owner_detached = true;
        s.detach_waker.take()
    });
    if let Some(w) = waker {
        w.wake();
    }
}

/// Wait while the bus must stay detached: the lease is active, or a console bus
/// command holds the pins. Handles natural deadline expiry, lease extension,
/// early release via `AT+I2CLEASE=0`, and the end of a console command.
pub async fn wait_until_released() {
    loop {
        let (until, busy, now) = free(|cs| {
            let s = STATE.borrow(cs).borrow();
            (s.until_tick, s.console_busy, Instant::now().as_ticks())
        });
        if until <= now && !busy {
            break;
        }
        // Parks until the lease or the busy flag changes, or the lease is no
        // longer active while no console command is running.
        let changed = poll_fn(|cx| {
            free(|cs| {
                let mut s = STATE.borrow(cs).borrow_mut();
                let now = Instant::now().as_ticks();
                if s.until_tick != until
                    || s.console_busy != busy
                    || (!s.console_busy && !s.is_active_at(now))
                {
                    Poll::Ready(())
                } else {
                    s.release_waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            })
        });
        if until > now {
            select(Timer::after(Duration::from_ticks(until - now)), changed).await;
        } else {
            changed.await;
        }
    }
}

/// Atomically transition from detached back to attached if no new lease has
/// been acquired and no console bus command is running. Returns `true` when the
/// caller may safely re-initialize `I2C1`.
pub fn try_reattach() -> bool {
    let now = Instant::now().as_ticks();
    free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        if s.is_active_at(now) || s.console_busy {
            false
        } else {
            s.owner_detached = false;
            true
        }
    })
}

/// Release the lease immediately (the keyboard re-attaches).
pub fn release() {
    let waker = free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.until_tick = 0;
        s.release_waker.take()
    });
    if let Some(w) = waker {
        w.wake();
    }
}

/// Mark a console bus command as running. Pair with [`console_exit`], or use
/// [`console_busy_guard`], which does the pairing on drop.
pub fn console_enter() {
    let waker = free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.console_busy = true;
        s.release_waker.take()
    });
    if let Some(w) = waker {
        w.wake();
    }
}

/// Mark the console bus command as finished. The caller must have driven the
/// pins to analog first. Wakes the parked pad task so it can re-attach.
pub fn console_exit() {
    let waker = free(|cs| {
        let mut s = STATE.borrow(cs).borrow_mut();
        s.console_busy = false;
        s.release_waker.take()
    });
    if let Some(w) = waker {
        w.wake();
    }
}

/// Holds the console-busy interlock for one bus command. Drop calls
/// [`console_exit`], so the guard must be dropped only after `PB8`/`PB9` are
/// back to analog.
pub struct ConsoleBusy;

/// Take the console-busy interlock. See [`ConsoleBusy`].
pub fn console_busy_guard() -> ConsoleBusy {
    console_enter();
    ConsoleBusy
}

impl Drop for ConsoleBusy {
    fn drop(&mut self) {
        console_exit();
    }
}

/// Time left on the lease; zero when none is held or it has expired.
pub fn remaining() -> Duration {
    let until = free(|cs| STATE.borrow(cs).borrow().until_tick);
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
