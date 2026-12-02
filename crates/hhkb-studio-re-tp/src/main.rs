#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;
use core::ptr;

use hhkb_studio_re_tp::config::EzI2cRegs;
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::csd::CsdScanner;
#[cfg(feature = "minimal")]
use hhkb_studio_re_tp::minimal::{self, Action, PinEscape};
use hhkb_studio_re_tp::pads::{DEFAULT_PAD_ID, DEFAULT_SENSITIVITY};
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::pads::{ACTIVE_PINS, MAX_ELECTRODES};
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::pipeline::TouchPipeline;
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::regs::peri;
use hhkb_studio_re_tp::regs::{
    cm0, cpuss, read_vol, srsslt, write_vol, CY_BOOTLOADABLE_APP_RUN_TYPE_PTR,
    CY_BOOTLOADABLE_START_BTLDR, FACTORY_I2C_ADDR_PTR, META_APP_MINOR_PTR, META_BL_VER_PTR,
    META_PAD_ID_PTR,
};
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::scb0;
use hhkb_studio_re_tp::scb0::Scb0State;
#[cfg(not(feature = "minimal"))]
use hhkb_studio_re_tp::wdt;

/// Shared state wrapper for single-core Cortex-M0 (accessed in critical sections / ISR).
struct SyncCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

static REGS: SyncCell<EzI2cRegs> = SyncCell(UnsafeCell::new(EzI2cRegs::new(
    DEFAULT_PAD_ID,
    0x0100,
    DEFAULT_SENSITIVITY,
)));
static SCB0: SyncCell<Scb0State> = SyncCell(UnsafeCell::new(Scb0State::new()));
/// Set by the WDT interrupt, taken by the main loop: one scan is due. Starts set so
/// the first scan runs at once.
#[cfg(not(feature = "minimal"))]
static WDT_TICK: SyncCell<bool> = SyncCell(UnsafeCell::new(true));

/// Reserved `.noinit` SRAM vector table (`0x2000_0000..0x2000_0063`, 25 words).
#[link_section = ".ram_vectors"]
#[no_mangle]
static mut RAM_VECTORS: [u32; 25] = [0; 25];

/// Reserved `.noinit` bootloader handoff byte (`0x2000_0064`).
#[link_section = ".bootload_flag"]
#[no_mangle]
static mut BOOTLOAD_FLAG: u32 = 0;

extern "C" {
    static mut _sdata: u32;
    static mut _edata: u32;
    static _sidata: u32;
    static mut _sbss: u32;
    static mut _ebss: u32;
    static _stack_start: u32;
}

#[link_section = ".vector_table.reset_vector"]
#[no_mangle]
pub static RESET_VECTOR: unsafe extern "C" fn() -> ! = Reset;

#[link_section = ".vector_table.exceptions"]
#[no_mangle]
pub static EXCEPTIONS: [unsafe extern "C" fn(); 14] = [
    default_handler, // NMI
    default_handler, // HardFault
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // SVCall
    default_handler, // Reserved
    default_handler, // Reserved
    default_handler, // PendSV
    default_handler, // SysTick
];

/// PSoC 4000 peripheral IRQ vector table (IRQs 0..8).
#[link_section = ".vector_table.interrupts"]
#[no_mangle]
pub static INTERRUPTS: [unsafe extern "C" fn(); 9] = [
    default_handler, // IRQ 0: GPIO Port 0
    default_handler, // IRQ 1: GPIO Port 1
    default_handler, // IRQ 2: GPIO Port 2
    default_handler, // IRQ 3: GPIO Port 3
    wdt_irq_handler, // IRQ 4: SRSSLT / WDT
    scb0_irq_handler, // IRQ 5: SCB0 (I2C Slave)
    default_handler, // IRQ 6: SPCIF
    default_handler, // IRQ 7: CSD (polled in scaffold; ready for async IRQ)
    default_handler, // IRQ 8: TCPWM0
];

/// Reset trampoline: interrupts off and MSP set before any stack use.
/// Stock bootloader jumps directly to app_entry, so MSP is forced to 0x2000_0800 here.
#[unsafe(naked)]
#[no_mangle]
pub unsafe extern "C" fn Reset() -> ! {
    core::arch::naked_asm!(
        "cpsid i",
        "ldr r0, =0x20000800",
        "mov sp, r0",
        "bl {entry}",
        "b .",
        entry = sym reset_rust,
    )
}

unsafe extern "C" fn reset_rust() -> ! {
    // Disable the WDT reset first, as stock does at boot (stock 0x3118).
    write_vol(srsslt::WDT_DISABLE_KEY, srsslt::WDT_KEY_DISABLE);

    // Copy .data from flash to SRAM (strictly above 0x2000_0068).
    let mut src = ptr::addr_of!(_sidata);
    let mut dst = ptr::addr_of_mut!(_sdata);
    let end = ptr::addr_of_mut!(_edata);
    while dst < end {
        ptr::write(dst, ptr::read(src));
        src = src.add(1);
        dst = dst.add(1);
    }

    // Zero .bss (strictly above 0x2000_0068; never touches 0x2000_0000..0x2000_0067).
    let mut bss = ptr::addr_of_mut!(_sbss);
    let ebss = ptr::addr_of_mut!(_ebss);
    while bss < ebss {
        ptr::write(bss, 0);
        bss = bss.add(1);
    }

    // Relocate Cortex-M0 vector table to SRAM 0x2000_0000 and set CPUSS_CONFIG.VECT_IN_RAM.
    let rom_vt = 0x0000_1280 as *const u32;
    let ram_vt = ptr::addr_of_mut!(RAM_VECTORS) as *mut u32;
    for i in 0..25 {
        ptr::write_volatile(ram_vt.add(i), ptr::read_volatile(rom_vt.add(i)));
    }
    write_vol(cpuss::CONFIG, cpuss::VECT_IN_RAM);

    // Minimal image: honour the INT-pin escape before anything else is configured.
    #[cfg(feature = "minimal")]
    startup_pin_check();

    // Ports, clocks and analog pump must be up before SCB0/CSD init in main_loop.
    init_ports_and_clocks();

    main_loop()
}

/// Stock `tp4` port, clock and analog-pump bring-up (stock `tp4` 0x1290..0x131e).
/// Runs with interrupts disabled, before any SCB0/CSD init.
unsafe fn init_ports_and_clocks() {
    // stock tp4 0x1290: HSIOM_PORT_SEL3. P3.0/P3.1 deep-sleep SCB I2C function (0xE), P3.2/P3.3 GPIO.
    write_vol(0x4002_0300 as *mut u32, 0x0000_00EE);

    // stock tp4 0x1290..: PRT0 DR=0xE9, PC2=0xF9.
    write_vol(0x4004_0000 as *mut u32, 0xE9);
    write_vol(0x4004_0018 as *mut u32, 0xF9);

    // stock tp4 0x1290..: PRT1 DR=0xF8, PC2=0xF9.
    write_vol(0x4004_0100 as *mut u32, 0xF8);
    write_vol(0x4004_0118 as *mut u32, 0xF9);

    // stock tp4 0x1290..: PRT2 DR=0x01, PC2=0x01.
    write_vol(0x4004_0200 as *mut u32, 0x01);
    write_vol(0x4004_0218 as *mut u32, 0x01);

    // stock tp4 0x1290..: PRT3 DR=0x07, PC=0x124 (P3.0/P3.1/P3.2 drive mode 4, open-drain drives low, released).
    write_vol(0x4004_0300 as *mut u32, 0x07);
    write_vol(0x4004_0308 as *mut u32, 0x124);

    // stock tp4 0x1290..: CPUSS FLASH_CTL = 0x11 while the clock tree is reconfigured.
    write_vol(0x4010_0030 as *mut u32, 0x11);

    // IMO to 32 MHz: trim sequence from stock (SRSS IMO registers and factory trim bytes).
    // a) clear low trim bits of SRSS 0x0F08.
    write_vol(0x4003_0F08 as *mut u32, read_vol(0x4003_0F08 as *const u32) & !7);
    // b) coarse trim from flash supervisory byte 0x0FFF_F1ED.
    write_vol(
        0x4003_0F0C as *mut u32,
        ptr::read_volatile(0x0FFF_F1ED as *const u8) as u32,
    );
    // c) clear low trim bits of SRSS 0x0F10.
    write_vol(0x4003_0F10 as *mut u32, read_vol(0x4003_0F10 as *const u32) & !7);
    // d) fine trim (7 bits) from flash supervisory byte 0x0FFF_F1D4 into SRSS 0x0F18.
    let v = read_vol(0x4003_0F18 as *const u32);
    let fine = ptr::read_volatile(0x0FFF_F1D4 as *const u8) as u32 & 0x7F;
    write_vol(0x4003_0F18 as *mut u32, (v & !0x7F) | fine);
    short_delay();
    // f) select IMO step 1 (SRSS 0x0F08 low bits = 1).
    let v = read_vol(0x4003_0F08 as *const u32);
    write_vol(0x4003_0F08 as *mut u32, (v & !7) | 1);
    short_delay();
    // h) select IMO step 2 (SRSS 0x0F08 low bits = 2).
    let v = read_vol(0x4003_0F08 as *const u32);
    write_vol(0x4003_0F08 as *mut u32, (v & !7) | 2);

    // Clock dividers via DIV_CMD (stock tp4 0x1290..): DIV_16_CTL3, CTL0, CTL1, CTL2.
    write_vol(0x4001_030C as *mut u32, 0x0F00);
    write_vol(0x4001_0000 as *mut u32, 0x8000_FF43);
    write_vol(0x4001_0300 as *mut u32, 0xFE00);
    write_vol(0x4001_0000 as *mut u32, 0x8000_FF40);
    write_vol(0x4001_0304 as *mut u32, 0xFE00);
    write_vol(0x4001_0000 as *mut u32, 0x8000_FF41);
    write_vol(0x4001_0308 as *mut u32, 0x0100);
    write_vol(0x4001_0000 as *mut u32, 0x8000_FF42);

    // CLK_SELECT = 0x44: HFCLK = IMO/2 = 16 MHz [inferred from stock].
    write_vol(0x4003_0028 as *mut u32, 0x44);

    // Peripheral clock dividers, all four copied from stock (which feeds SCB0 vs CSD not needed here).
    write_vol(0x4001_010C as *mut u32, 0x43); // PCLK_CTL3
    write_vol(0x4001_0108 as *mut u32, 0x40); // PCLK_CTL2
    write_vol(0x4001_0104 as *mut u32, 0x41); // PCLK_CTL1
    write_vol(0x4001_0100 as *mut u32, 0x42); // PCLK_CTL0

    // Clock tree done: FLASH_CTL back to 0.
    write_vol(0x4010_0030 as *mut u32, 0);

    // Analog pump [inferred from stock: purpose not traced].
    let v = read_vol(0x4002_2000 as *const u32);
    write_vol(0x4002_2000 as *mut u32, v | 0x8000_0000);
    let v = read_vol(0x4003_0028 as *const u32);
    write_vol(0x4003_0028 as *mut u32, v | 0x20);
}

/// Minimal image: if P3.2 (INT) reads low at startup, sample it like the main loop does and
/// enter the bootloader when the escape fires; continue as soon as it reads high.
/// P3.2 is first put in the same state `init_ports_and_clocks` gives it (open-drain, released),
/// so the input buffer is enabled and the read is meaningful. The stock bootloader holds
/// P3.2 low and jumps here without a reset, so the pin is also handed back to GPIO
/// (`HSIOM_PORT_SEL3` bits 8..11 = 0) and given one sample period to rise before the
/// first read; otherwise the bootloader's own low would fire the escape at every start.
#[cfg(feature = "minimal")]
unsafe fn startup_pin_check() {
    let sel3 = 0x4002_0300 as *mut u32;
    write_vol(sel3, read_vol(sel3) & !(0xF << 8));
    write_vol(0x4004_0300 as *mut u32, 0x07);
    write_vol(0x4004_0308 as *mut u32, 0x124);
    sample_delay();
    let mut escape = PinEscape::new();
    while int_is_low() {
        if escape.sample(true) {
            enter_bootloader();
        }
        sample_delay();
    }
}

#[cfg(feature = "minimal")]
/// P3.2 (INT) level via `PRT3_PS` bit 2.
unsafe fn int_is_low() -> bool {
    read_vol(0x4004_0304 as *const u32) & (1 << 2) == 0
}

#[cfg(feature = "minimal")]
/// Busy-wait `SAMPLE_CYCLES` loop iterations.
fn sample_delay() {
    for i in 0..minimal::SAMPLE_CYCLES {
        core::hint::black_box(i);
    }
}

/// Short settle delay for IMO trim steps. `black_box` keeps the loop from being optimized away.
#[inline(always)]
fn short_delay() {
    for i in 0..13u32 {
        core::hint::black_box(i);
    }
}

/// Shared startup: identity registers and SCB0. Returns after SCB0 init (interrupts still off).
unsafe fn init_i2c() {
    // 1. Read factory 7-bit I2C slave address from bootloader flash byte 0x0000_127F.
    let raw_addr = ptr::read_volatile(FACTORY_I2C_ADDR_PTR);
    let i2c_addr = if (0x08..=0x77).contains(&raw_addr) {
        raw_addr
    } else {
        // Never fall back to another pad's address: answer on this build's own.
        hhkb_studio_re_tp::pads::DEFAULT_I2C_ADDR
    };

    // 2. Mirror row 255 metadata (bootloader version @ 0x3FD2 -> regs 0x0A..0x0B,
    //    app minor @ 0x3FD6 -> reg 0x05, pad_id @ 0x3FD7 -> reg 0x06) into EZI2C buffer.
    let meta_ver = ptr::read_volatile(META_BL_VER_PTR);
    let meta_minor = ptr::read_volatile(META_APP_MINOR_PTR);
    let meta_pad_id = ptr::read_volatile(META_PAD_ID_PTR);
    let pad_id = if meta_pad_id != 0x00 && meta_pad_id != 0xFF {
        meta_pad_id
    } else {
        DEFAULT_PAD_ID
    };
    let app_ver = if meta_ver != 0x0000 && meta_ver != 0xFFFF {
        meta_ver
    } else {
        0x0100
    };
    (*REGS.0.get()).set_identity(
        pad_id,
        app_ver,
        if meta_minor == 0xFF { 0 } else { meta_minor },
    );
    (*SCB0.0.get()).init(i2c_addr);
}

#[cfg(not(feature = "minimal"))]
unsafe fn main_loop() -> ! {
    init_i2c();
    // 3. Initialize peripherals: CSD (CapSense), WDT (DeepSleep). SCB0 is up (init_i2c).
    let mut csd = CsdScanner::new();
    csd.init(12);
    wdt::init();

    // Enable NVIC IRQs: WDT (4) and SCB0 (5).
    write_vol(
        cm0::NVIC_ICPR,
        (1 << cm0::IRQ_WDT) | (1 << cm0::IRQ_SCB0),
    );
    write_vol(
        cm0::NVIC_ISER,
        (1 << cm0::IRQ_WDT) | (1 << cm0::IRQ_SCB0),
    );

    #[cfg(target_arch = "arm")]
    core::arch::asm!("cpsie i", options(nomem, nostack));

    let mut pipeline = TouchPipeline::new(ACTIVE_PINS.len());
    let mut raw_counts = [0u16; MAX_ELECTRODES];
    let mut idle_frames: u16 = 0;
    // INT (active-low, level held until the master reads). Released after `INT_HOLD_SCANS`
    // scan periods if no STOP has released it earlier.
    let mut int_pending = false;
    let mut int_age: u8 = 0;

    loop {
        // Check stock-compatible bootloader entry request (reg 0x04 == 0xAA). Wait for the
        // transfer's STOP, so the host sees its write complete before the reset.
        let enter_bl = critical_section(|| {
            (*REGS.0.get()).bootloader_requested && !(*SCB0.0.get()).is_busy()
        });
        if enter_bl {
            enter_bootloader();
        }

        // Apply any STM32-committed runtime pipeline config (0x20..0x2F).
        if let Some(new_cfg) = critical_section(|| (*REGS.0.get()).take_committed_config()) {
            csd.set_resolution_bits(new_cfg.csd_bits);
            pipeline.apply_config(new_cfg);
        }

        // One scan per WDT tick. Host traffic also wakes the core (SCB0 IRQ);
        // scanning on those wakes would run every frame-counted timer fast
        // while the host polls.
        if !critical_section(|| core::mem::replace(&mut *WDT_TICK.0.get(), false)) {
            sleep_until_irq();
            continue;
        }

        // Scan all electrodes for this pad.
        csd.scan_all(ACTIVE_PINS, &mut raw_counts);

        // Run filter + mapper and update EZI2C register bank atomically.
        let (touched, pulse_int) = critical_section(|| {
            let regs = &mut *REGS.0.get();
            let pulse = pipeline.process_frame(&raw_counts, regs);
            let is_touched = regs.buf[0x11] != 0;
            (is_touched, pulse)
        });

        // Age an outstanding INT and release it if the master has not stopped it yet.
        if int_pending {
            int_age = int_age.saturating_add(1);
            if int_age >= INT_HOLD_SCANS {
                scb0::int_release();
                int_pending = false;
            }
        }

        if pulse_int {
            scb0::int_assert();
            int_pending = true;
            int_age = 0;
        }

        // Power state & next WDT wake period.
        let idle_limit_frames =
            ((pipeline.cfg.idle_timeout_ds as u16) * (pipeline.cfg.active_hz as u16)) / 10;
        let next_hz = if touched {
            idle_frames = 0;
            critical_section(|| (*REGS.0.get()).set_power_state(0x01));
            pipeline.cfg.active_hz
        } else if pipeline.cfg.idle_timeout_ds == 255 || pipeline.cfg.sleep_hz == 0 {
            critical_section(|| (*REGS.0.get()).set_power_state(0x01));
            pipeline.cfg.active_hz
        } else {
            idle_frames = idle_frames.saturating_add(1);
            if idle_frames >= idle_limit_frames {
                critical_section(|| (*REGS.0.get()).set_power_state(0x03));
                pipeline.cfg.sleep_hz
            } else {
                critical_section(|| (*REGS.0.get()).set_power_state(0x01));
                pipeline.cfg.active_hz
            }
        };

        wdt::arm_next_wake_hz(next_hz);
        sleep_until_irq();
    }
}

/// Sleep until the next interrupt.
///
/// Deep sleep only if no transfer is in flight: checked and entered inside one critical
/// section so an address match cannot slip in between. The SCB0 clock divider is
/// stopped around deep sleep and restarted after wake (likely; SCB datasheet
/// pp.56, 86; PCLK_CTL0 = SCB0 is an assumption). Otherwise plain wfi; the WDT wake
/// and the SCB0 IRQ still wake the core.
#[cfg(not(feature = "minimal"))]
unsafe fn sleep_until_irq() {
    critical_section(|| {
        // A tick that landed since the caller last looked must not be slept through:
        // the WDT match is one-shot until the next arm.
        if *WDT_TICK.0.get() {
            return;
        }
        let idle = !(*SCB0.0.get()).is_busy()
            && read_vol(hhkb_studio_re_tp::regs::scb0::I2C_STATUS) & I2C_STATUS_BUS_BUSY == 0;
        match idle {
            true => {
                write_vol(peri::DIV_CMD, SCB0_DIV_DISABLE);
                wdt::enter_deepsleep();
                write_vol(peri::DIV_CMD, SCB0_DIV_ENABLE);
            }
            false => {
                write_vol(cm0::SCB_SCR, read_vol(cm0::SCB_SCR) & !cm0::SCR_SLEEPDEEP);
                #[cfg(target_arch = "arm")]
                core::arch::asm!("wfi", options(nomem, nostack));
            }
        }
    });
}

/// `SCB0.I2C_STATUS` bit 0: bus busy (a transfer, to any slave, is in progress).
#[cfg(not(feature = "minimal"))]
const I2C_STATUS_BUS_BUSY: u32 = 1 << 0;
/// `PERI_DIV_CMD` disable / enable of the 16-bit divider 2 that `PCLK_CTL0 = 0x42` selects.
#[cfg(not(feature = "minimal"))]
const SCB0_DIV_DISABLE: u32 = 0x4000_0042;
#[cfg(not(feature = "minimal"))]
const SCB0_DIV_ENABLE: u32 = 0x8000_FF42;

#[cfg(feature = "minimal")]
unsafe fn main_loop() -> ! {
    init_i2c();

    // Only SCB0 is enabled in the NVIC (by Scb0State::init). No CSD, no WDT, no deep sleep,
    // and INT (P3.2) is never driven low: this image only answers I2C and watches for the
    // two escape hatches (reg 0x04 = 0xAA, INT held low by the STM32).
    (*REGS.0.get()).set_minimal_identity(minimal::MINIMAL_KIND, minimal::MINIMAL_REV);
    write_vol(cm0::NVIC_ICPR, 1 << cm0::IRQ_SCB0);
    #[cfg(target_arch = "arm")]
    core::arch::asm!("cpsie i", options(nomem, nostack));

    let mut escape = PinEscape::new();
    loop {
        let pin = escape.sample(int_is_low());
        let action = critical_section(|| {
            minimal::decide(&*REGS.0.get(), (*SCB0.0.get()).is_busy(), pin)
        });
        if action == Action::EnterBootloader {
            enter_bootloader();
        }
        sample_delay();
    }
}

/// Scan periods an INT stays asserted before the main loop releases it. INT is asserted when
/// a frame is published, released on the STOP of a transfer addressed to the pad (`Scb0State::on_irq`
/// end path), or here after this many scans if no STOP came.
#[cfg(not(feature = "minimal"))]
const INT_HOLD_SCANS: u8 = 20;

/// Stock PSoC 4 `Bootloadable_Load()` contract:
/// write `0x40` to `0x2000_0064` and trigger `SCB->AIRCR = 0x05FA_0004` (`SYSRESETREQ`).
unsafe fn enter_bootloader() -> ! {
    #[cfg(target_arch = "arm")]
    core::arch::asm!("cpsid i", options(nostack));

    ptr::write_volatile(CY_BOOTLOADABLE_APP_RUN_TYPE_PTR, CY_BOOTLOADABLE_START_BTLDR);
    #[cfg(target_arch = "arm")]
    core::arch::asm!("dsb", options(nomem, nostack));

    write_vol(cm0::SCB_AIRCR, cm0::AIRCR_VECTKEY_SYSRESETREQ);

    loop {
        #[cfg(target_arch = "arm")]
        core::arch::asm!("wfi", options(nomem, nostack));
    }
}

#[inline(always)]
unsafe fn critical_section<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "arm")]
    core::arch::asm!("cpsid i", options(nostack));
    let r = f();
    #[cfg(target_arch = "arm")]
    core::arch::asm!("cpsie i", options(nostack));
    r
}

unsafe extern "C" fn wdt_irq_handler() {
    // The minimal image never enables IRQ 4.
    #[cfg(not(feature = "minimal"))]
    {
        wdt::clear_irq();
        *WDT_TICK.0.get() = true;
    }
}

unsafe extern "C" fn scb0_irq_handler() {
    (*SCB0.0.get()).on_irq(&mut *REGS.0.get());
}

/// NMI, HardFault and every unused exception or IRQ. A pad cannot be reset or
/// re-flashed from outside once its application stops answering, so a fault
/// must never spin: it goes back to the bootloader, where the host can load
/// another image.
unsafe extern "C" fn default_handler() {
    enter_bootloader()
}

/// Same rule as `default_handler`: a panic returns the pad to its bootloader.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { enter_bootloader() }
}
