//! Board support for the HHKB Studio (PD-ID100, STM32L433RCT6) running as an
//! application under PFU's own HID bootloader.
//!
//! Everything here follows from one constraint: the flash is read-protected
//! (RDP 1), so there is no debugger and no ROM-DFU write path. PFU's
//! bootloader is the only way to replace an image, and a firmware that cannot
//! get back into it leaves the keyboard stuck. `boot` and `failsafe` exist to
//! make every failure end in that bootloader.
//!
//! Facts marked "stock" were read out of PFU's B0.09 `MAIN` image; the
//! addresses are in `../../../docs/stock-firmware.md`.
#![no_std]

pub mod boot;
pub mod clocks;
pub mod console;
pub mod failsafe;
pub mod gpio;
pub mod i2c;
pub mod lease;
pub mod matrix;
pub mod shell;

#[doc(hidden)]
pub use heapless as __heapless;

/// Defines the reset hook, the HardFault handler and the panic handler of a
/// firmware binary. The two handlers end in PFU's bootloader.
///
/// Invoked once in each binary instead of living here as plain items, so the
/// symbols are certain to reach the link.
#[macro_export]
macro_rules! runtime {
    () => {
        // Reset hook, called by cortex-m-rt before RAM is initialised. PFU's
        // bootloader has had USB running before it jumps here and nothing is
        // known about the state it leaves, so: mask interrupts, disable and
        // clear every NVIC line, stop SysTick. `boot::early` unmasks again.
        core::arch::global_asm!(
            ".section .text.__pre_init, \"ax\"",
            ".global __pre_init",
            ".type __pre_init, %function",
            ".thumb_func",
            "__pre_init:",
            "cpsid i",
            "ldr r0, =0xE000E180", // NVIC_ICER0
            "ldr r1, =0xE000E280", // NVIC_ICPR0
            "mvn r2, #0",
            "movs r3, #8",
            "1:",
            "str r2, [r0], #4",
            "str r2, [r1], #4",
            "subs r3, #1",
            "bne 1b",
            "ldr r0, =0xE000E010", // SysTick CTRL
            "movs r1, #0",
            "str r1, [r0]",
            "bx lr",
            ".pool",
        );

        #[cortex_m_rt::exception]
        unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
            $crate::boot::enter_pfu_bootloader()
        }

        #[panic_handler]
        fn __studio_panic(_info: &core::panic::PanicInfo) -> ! {
            $crate::boot::enter_pfu_bootloader()
        }
    };
}
