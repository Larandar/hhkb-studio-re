//! The task that keeps a misbehaving image from stranding the keyboard.
//!
//! Three ways back to PFU's bootloader need no working firmware logic beyond
//! this module and `boot`:
//!
//! 1. the executor stops running: the watchdog started in `boot::early` fires,
//!    and the next boot sees its own watchdog reset and enters the bootloader;
//! 2. USB never enumerates: after `usb_deadline` this task enters it;
//! 3. a panic or HardFault: the handlers from `runtime!` enter it.
//!
//! The fourth, holding a key while plugging in, is `matrix::any_key_held`.

use embassy_stm32::pac;
use embassy_time::{Duration, Instant, Timer};

use crate::boot;

/// True once the host has assigned a USB address.
pub fn usb_enumerated() -> bool {
    pac::USB.daddr().read().add() != 0
}

/// Feeds the watchdog forever. Join it with the firmware's main future.
///
/// `usb_deadline`: how long the host gets to enumerate the device before the
/// firmware gives up and enters the bootloader. Once enumerated, later
/// suspends and unplugs are not treated as failures. On a charger with no
/// data lines this always triggers; a power cycle starts the firmware again.
pub async fn run(usb_deadline: Duration) -> ! {
    let start = Instant::now();
    let mut enumerated = false;
    loop {
        boot::feed_watchdog();
        enumerated |= usb_enumerated();
        if !enumerated && start.elapsed() > usb_deadline {
            boot::enter_pfu_bootloader();
        }
        Timer::after(Duration::from_millis(500)).await;
    }
}
