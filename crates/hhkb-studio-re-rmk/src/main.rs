//! hhkb-studio-re-rmk: wired-only RMK firmware for the HHKB Studio.
//!
//! Scope of this first cut: the key matrix and the three mouse buttons over
//! USB, plus the prober's AT console on a second interface (USB serial). The
//! gesture pads, the pointing stick and the Bluetooth chip keep their stock
//! firmware and are not driven. No flash storage: nothing is written above the
//! image, so the stock settings area survives.
//!
//! The console has the shell's common set only (`INFO`, `DUMP`, `I2CLEASE`,
//! `SCAN`, `READ`, `BOOT`, `RESET`): the prober's pin diagnostics would
//! reconfigure pins RMK is scanning.
//!
//! Ways back to PFU's bootloader, to flash anything else (stock included):
//! `AT+BOOT` on the console; hold any key while plugging in USB; or wait, if
//! the firmware fails to enumerate (20 s), hangs (watchdog), panics or faults.
//! See `hhkb_studio_re_board::failsafe`. Last resort: SW1 held 5 s, ST's ROM DFU.
#![no_std]
#![no_main]

mod keymap;

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_stm32::gpio::{AnyPin, Input, Level, Output, Pull, Speed};
use embassy_stm32::usb::{Driver, InterruptHandler};
use embassy_stm32::{Peri, bind_interrupts, peripherals};
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use keymap::{COL, ROW};
use rmk::config::{BehaviorConfig, DeviceConfig, PositionalConfig};
use rmk::debounce::default_debouncer::DefaultDebouncer;
use rmk::keyboard::Keyboard;
use rmk::matrix::Matrix;
use rmk::usb::UsbTransport;
use rmk::{KeymapData, initialize_keymap, run_all};
use static_cell::StaticCell;
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::shell::{self, NoExtra};
use hhkb_studio_re_board::{boot, failsafe, matrix};

hhkb_studio_re_board::runtime!();

bind_interrupts!(struct Irqs {
    USB => InterruptHandler<peripherals::USB>;
});

const USB_DEADLINE: Duration = Duration::from_secs(20);

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let cause = boot::early();
    let p = embassy_stm32::init(hhkb_studio_re_board::clocks::config());

    // The escape hatch that needs no keymap and no USB: any key held at
    // power-on. Checked with the stock scan method, before RMK owns the pins.
    if matrix::any_key_held() {
        boot::enter_pfu_bootloader();
    }

    // Same pins and order as `hhkb_studio_re_board::matrix`. Stock pulls a row low and
    // reads columns under pull-ups; RMK scans active-high, so the diode
    // direction (column -> row) makes columns the outputs and rows the inputs.
    // PC13..PC15 can only source a few mA at low speed, which a pull-down
    // input is far below.
    let row_pins = [
        Input::new(p.PB15, Pull::Down),
        Input::new(p.PB14, Pull::Down),
        Input::new(p.PB13, Pull::Down),
        Input::new(p.PB12, Pull::Down),
        Input::new(p.PB11, Pull::Down),
        Input::new(p.PB10, Pull::Down),
        Input::new(p.PA15, Pull::Down),
    ];
    let col = |pin: Peri<'static, AnyPin>| Output::new(pin, Level::Low, Speed::Low);
    let col_pins = [
        col(p.PC15.into()),
        col(p.PC14.into()),
        col(p.PC2.into()),
        col(p.PC12.into()),
        col(p.PC11.into()),
        col(p.PC10.into()),
        col(p.PC9.into()),
        col(p.PC8.into()),
        col(p.PC7.into()),
        col(p.PC6.into()),
        col(p.PC0.into()),
        col(p.PC4.into()),
        col(p.PC3.into()),
        col(p.PC1.into()),
        col(p.PC13.into()),
    ];

    let driver = Driver::new(p.USB, Irqs, p.PA12, p.PA11);

    // pid.codes test ID, not PFU's 04fe:0016: PFU's tools must not take this
    // for the stock firmware.
    let device_config = DeviceConfig {
        vid: 0x1209,
        pid: 0x0001,
        manufacturer: "hhkb-studio-re",
        product_name: "HHKB Studio (RMK)",
        serial_number: embassy_stm32::uid::uid_hex(),
    };

    let mut keymap_data = KeymapData::new(keymap::default_keymap());
    let mut behavior_config = BehaviorConfig::default();
    let positional_config = PositionalConfig::default();
    let keymap =
        initialize_keymap(&mut keymap_data, &mut behavior_config, &positional_config).await;

    let debouncer = DefaultDebouncer::new();
    let mut matrix = Matrix::<_, _, _, ROW, COL, true>::new(row_pins, col_pins, debouncer);
    let mut keyboard = Keyboard::new(&keymap);
    // RMK's builder leaves descriptor room for one more function: the console.
    static CDC_STATE: StaticCell<State> = StaticCell::new();
    let mut transport = UsbTransport::builder(driver, device_config);
    let cdc = CdcAcmClass::new(transport.usb_builder(), CDC_STATE.init(State::new()), 64);
    let mut usb_transport = transport.build();
    let (tx, rx) = cdc.split();
    let mut con = Console::new(tx, rx);

    join3(
        run_all!(matrix, usb_transport, keyboard),
        shell::run(&mut con, cause, &mut NoExtra),
        failsafe::run(USB_DEADLINE),
    )
    .await;
}
