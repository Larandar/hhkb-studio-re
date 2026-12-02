//! hhkb-studio-re-rmk: wired-only RMK firmware for the HHKB Studio.
//!
//! Scope: the key matrix and the three mouse buttons over USB HID, the four
//! CY8C4014LQI-422 rim gesture touchpads over hardware `I2C1` (woken by
//! `EXTI`, then polled while touched) exposed as USB MIDI, plus the prober's
//! AT console on USB CDC-ACM (with cooperative `AT+I2CLEASE` handoff). A
//! `USART2` task tracks the Bluetooth chip's presence, version, address and
//! paired slots; keyboard reports are not sent over Bluetooth yet. The
//! pointing stick and the Bluetooth chip keep their stock firmware. No flash
//! storage: nothing is written above the image, so the stock settings area
//! survives.
//!
//! Touchpad gestures (tap, hold, slide steps per zone) are also injected as
//! key events at virtual keymap rows 7..10 (see `zonekeys`); the scanner stays
//! at `SCAN_ROW` rows.
//!
//! The console has the shell's common set (`INFO`, `DUMP`, `I2CLEASE`, `SCAN`,
//! `READ`, `WRRD`, `I2CWATCH`, `REGWATCH`, `BOOT`, `RESET`) plus `AT+BTSTAT`,
//! `AT+PADSTAT` and `AT+PADZONE`: the prober's pin diagnostics would
//! reconfigure pins RMK is scanning.
//!
//! Ways back to PFU's bootloader, to flash anything else (stock included):
//! `AT+BOOT` on the console; hold any key while plugging in USB; or wait, if
//! the firmware fails to enumerate (20 s), hangs (watchdog), panics or faults.
//! See `hhkb_studio_re_board::failsafe`. Last resort: SW1 held 5 s, ST's ROM DFU.
#![no_std]
#![no_main]

mod bt;
mod keymap;
mod touchpad;
mod zonekeys;

use core::fmt::{self, Display};

use bt::BtHardware;
use embassy_executor::Spawner;
use embassy_futures::join::{join3, join4};
use embassy_stm32::exti::{self, ExtiInput};
use embassy_stm32::gpio::{AnyPin, Input, Level, Output, Pull, Speed};
use embassy_stm32::usart;
use embassy_stm32::usb::{self, Driver};
use embassy_stm32::{Peri, bind_interrupts, dma, i2c, interrupt, peripherals};
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::class::midi::MidiClass;
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::shell::{self, Extra, Reply};
use hhkb_studio_re_board::{boot, failsafe, matrix, out};
use hhkb_studio_re_proto::bt::BtAddr;
use keymap::{COL, SCAN_ROW};
use rmk::config::{BehaviorConfig, DeviceConfig, PositionalConfig};
use rmk::debounce::default_debouncer::DefaultDebouncer;
use rmk::keyboard::Keyboard;
use rmk::matrix::Matrix;
use rmk::usb::UsbTransport;
use rmk::{KeymapData, initialize_keymap, run_all};
use static_cell::StaticCell;
use touchpad::TouchpadHardware;

hhkb_studio_re_board::runtime!();

bind_interrupts!(pub(crate) struct Irqs {
    USB => usb::InterruptHandler<peripherals::USB>;
    I2C1_EV => i2c::EventInterruptHandler<peripherals::I2C1>;
    I2C1_ER => i2c::ErrorInterruptHandler<peripherals::I2C1>;
    DMA1_CHANNEL6 => dma::InterruptHandler<peripherals::DMA1_CH6>;
    DMA1_CHANNEL7 => dma::InterruptHandler<peripherals::DMA1_CH7>;
    DMA2_CHANNEL6 => dma::InterruptHandler<peripherals::DMA2_CH6>;
    DMA2_CHANNEL7 => dma::InterruptHandler<peripherals::DMA2_CH7>;
    USART2 => usart::InterruptHandler<peripherals::USART2>;
    EXTI0 => exti::InterruptHandler<interrupt::typelevel::EXTI0>;
    EXTI1 => exti::InterruptHandler<interrupt::typelevel::EXTI1>;
    EXTI2 => exti::InterruptHandler<interrupt::typelevel::EXTI2>;
    EXTI3 => exti::InterruptHandler<interrupt::typelevel::EXTI3>;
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

    let pad_hw = TouchpadHardware {
        i2c1: p.I2C1,
        scl: p.PB8,
        sda: p.PB9,
        tx_dma: p.DMA2_CH7,
        rx_dma: p.DMA2_CH6,
        int_sl: ExtiInput::new(p.PB2, p.EXTI2, Pull::None, Irqs),
        int_fl: ExtiInput::new(p.PB3, p.EXTI3, Pull::None, Irqs),
        int_fr: ExtiInput::new(p.PB1, p.EXTI1, Pull::None, Irqs),
        int_sr: ExtiInput::new(p.PB0, p.EXTI0, Pull::None, Irqs),
    };

    let bt_hw = BtHardware {
        usart2: p.USART2,
        rx: p.PA3,
        tx: p.PA2,
        tx_dma: p.DMA1_CH7,
        rx_dma: p.DMA1_CH6,
    };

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
    let mut matrix = Matrix::<_, _, _, SCAN_ROW, COL, true>::new(row_pins, col_pins, debouncer);
    let mut keyboard = Keyboard::new(&keymap);
    // RMK's builder allocates 384 B of config descriptor space: HID keyboard (32 B)
    // + HID composite (25 B) + CDC-ACM (66 B) + USB MIDI (96 B) + header (9 B) = 228 B.
    // STM32L433 has 8 bidirectional endpoints (6 used: EP0..EP5) and 1024 B PMA (~482 B used).
    static CDC_STATE: StaticCell<State> = StaticCell::new();
    let mut transport = UsbTransport::builder(driver, device_config);
    let cdc = CdcAcmClass::new(transport.usb_builder(), CDC_STATE.init(State::new()), 64);
    let midi = MidiClass::new(transport.usb_builder(), 1, 1, 64);
    let mut usb_transport = transport.build();
    let (tx, rx) = cdc.split();
    let (midi_tx, mut midi_rx) = midi.split();
    // Nothing uses MIDI from the host, but the OUT endpoint must be read or
    // it refuses every packet and a host that writes to all ports stalls.
    let drain_midi = async {
        let mut buf = [0u8; 64];
        loop {
            if midi_rx.read_packet(&mut buf).await.is_err() {
                midi_rx.wait_connection().await;
            }
        }
    };
    let mut con = Console::new(tx, rx);

    join3(
        join4(
            run_all!(matrix, usb_transport, keyboard),
            touchpad::run(pad_hw, midi_tx),
            shell::run(&mut con, cause, &mut RmkExtra),
            failsafe::run(USB_DEADLINE),
        ),
        embassy_futures::join::join(bt::run(bt_hw), drain_midi),
        zonekeys::run(),
    )
    .await;
}

/// Console commands beyond the common set.
struct RmkExtra;

impl Extra for RmkExtra {
    const HELP: &'static [&'static str] = &[
        "+HELP: AT+BTSTAT                     Bluetooth link status, counters and last 16 frames",
        "+HELP: AT+PADSTAT                    touch-pad task counters and last frames",
        "+HELP: AT+PADZONE                    zone gesture counters and last 16 gestures",
    ];

    async fn run(&mut self, con: &mut Console<'_>, verb: &str, _args: &[&str]) -> Option<Reply> {
        match verb {
            "BTSTAT" => btstat(con).await,
            "PADSTAT" => padstat(con).await,
            "PADZONE" => padzone(con).await,
            _ => return None,
        }
        Some(Ok(()))
    }
}

async fn padstat(con: &mut Console<'_>) {
    use touchpad::stat::{self, get};
    out!(
        con,
        "+PADSTAT: wake_sl={} wake_fl={} wake_fr={} wake_sr={} read_ok={} i2c_err={} i2c_timeout={} last_i2c={} lost={}",
        get(&stat::WAKES[0]),
        get(&stat::WAKES[1]),
        get(&stat::WAKES[2]),
        get(&stat::WAKES[3]),
        get(&stat::READ_OK),
        get(&stat::I2C_ERR),
        get(&stat::I2C_TIMEOUT),
        stat::LAST_I2C.load(core::sync::atomic::Ordering::Relaxed),
        get(&stat::LOST),
    );
    out!(
        con,
        "+PADERR: misaligned={} truncated={} reserved={} range={} inconsistent={} midi_ok={} midi_fail={}",
        get(&stat::PARSE_ERR[0]),
        get(&stat::PARSE_ERR[1]),
        get(&stat::PARSE_ERR[2]),
        get(&stat::PARSE_ERR[3]),
        get(&stat::PARSE_ERR[4]),
        get(&stat::MIDI_OK),
        get(&stat::MIDI_FAIL),
    );
    out!(con, "+PADFRAME: good={} bad={}", Hex(&stat::load(&stat::LAST_GOOD)), Hex(&stat::load(&stat::LAST_BAD)));
    // Pin modes first: an analog pin (mode 3, nobody owns it) always reads 0,
    // so the levels only mean something in mode 0 (input) or 2 (I2C).
    let gpiob = embassy_stm32::pac::GPIOB;
    let moder = gpiob.moder().read().0;
    let idr = gpiob.idr().read().0;
    let bit = |n: u32| (idr >> n) & 1;
    out!(
        con,
        "+PADBUS: attached={} detaches={} lease_ms={} scl_mode={} sda_mode={} scl={} sda={} pb0={} pb1={} pb2={} pb3={}",
        get(&stat::ATTACHED),
        get(&stat::DETACHES),
        hhkb_studio_re_board::lease::remaining().as_millis(),
        (moder >> 16) & 3,
        (moder >> 18) & 3,
        bit(8),
        bit(9),
        bit(0),
        bit(1),
        bit(2),
        bit(3),
    );
}

async fn padzone(con: &mut Console<'_>) {
    use core::sync::atomic::Ordering::Relaxed;
    out!(
        con,
        "+PADZONE: injected={} dropped={} events={}",
        zonekeys::INJECTED.load(Relaxed),
        zonekeys::DROPPED.load(Relaxed),
        touchpad::stat::get(&touchpad::stat::ZONE_EVENTS),
    );
    for e in zonekeys::log_snapshot().into_iter().flatten() {
        let pad = ["sl", "fl", "fr", "sr"][usize::from(e.pad).min(3)];
        out!(con, "+PADZONE: t={} pad={} zone={} kind={}", e.t_ms, pad, e.zone, e.kind.name());
    }
}

async fn btstat(con: &mut Console<'_>) {
    let s = bt::snapshot();
    out!(
        con,
        "+BTSTAT: present={} version={} addr={} paired={} link={}",
        u8::from(s.present),
        Opt(s.version.map(Ascii)),
        Opt(s.addr.map(BtAddr)),
        Opt(s.paired.map(Hex1)),
        s.link,
    );
    out!(
        con,
        "+BTSTAT: tx_cmds={} acks={} ack_timeouts={} ack_max_ms={} rx_frames={} rx_resets={} batt_req={}",
        s.tx_cmds,
        s.acks,
        s.ack_timeouts,
        s.ack_max_ms,
        s.rx_frames,
        s.rx_resets,
        s.batt_req,
    );
    for e in s.log() {
        out!(
            con,
            "+BTLOG: t={} dir={} hex={}",
            e.t_ms,
            if e.tx { "tx" } else { "rx" },
            Hex(&e.bytes[..e.len as usize]),
        );
    }
}

/// Prints `-` for `None`.
struct Opt<T>(Option<T>);

impl<T: Display> Display for Opt<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(v) => v.fmt(f),
            None => f.write_str("-"),
        }
    }
}

/// Four version bytes as text; anything not printable shows as `?`.
struct Ascii([u8; 4]);

impl Display for Ascii {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in &self.0 {
            let c = if b.is_ascii_graphic() { b as char } else { '?' };
            write!(f, "{c}")?;
        }
        Ok(())
    }
}

/// A slot mask as `0x` and two hex digits.
struct Hex1(u8);

impl Display for Hex1 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:02X}", self.0)
    }
}

/// Bytes as uppercase hex, no separators.
struct Hex<'a>(&'a [u8]);

impl Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}
