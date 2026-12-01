//! hhkb-studio-re-prober: a read-mostly diagnostic firmware for the HHKB Studio.
//!
//! It replaces the stock app at 0x08008400, enumerates as a USB serial port
//! (`1209:0001`), and answers AT commands: chip and protection state
//! (`AT+INFO`), flash and RAM reads (`AT+DUMP`: code running from flash may
//! read flash under RDP 1), the matrix (`AT+MATRIX`, `AT+PAIRS`), a pin survey
//! (`AT+SURVEY`), the pad I²C bus (`AT+I2CLEASE`, `AT+SCAN`, `AT+READ`), and
//! the way back into PFU's bootloader (`AT+BOOT`).
//!
//! Electrically it does only what the stock firmware does: inputs with
//! internal pulls, and open-drain outputs held low. It never drives a pin high.
#![no_std]
#![no_main]

mod legend;

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_futures::select::{Either, select};
use embassy_stm32::usb::{Driver, InterruptHandler};
use embassy_stm32::{bind_interrupts, peripherals};
use embassy_time::{Duration, Timer};
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::{Builder, Config};
use static_cell::StaticCell;
use hhkb_studio_re_board::boot;
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::gpio::{Pin, Pull};
use hhkb_studio_re_board::shell::{self, Extra, Reply};
use hhkb_studio_re_board::{failsafe, matrix, out};

hhkb_studio_re_board::runtime!();

bind_interrupts!(struct Irqs {
    USB => InterruptHandler<peripherals::USB>;
});

/// How long the host gets to enumerate the prober before it returns to the
/// bootloader on its own.
const USB_DEADLINE: Duration = Duration::from_secs(20);

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let cause = boot::early();
    let p = embassy_stm32::init(hhkb_studio_re_board::clocks::config());

    let driver = Driver::new(p.USB, Irqs, p.PA12, p.PA11);

    // pid.codes test ID, not PFU's 04fe:0016: nothing should mistake this for
    // the stock firmware.
    let mut config = Config::new(0x1209, 0x0001);
    config.manufacturer = Some("hhkb-studio-re");
    config.product = Some("HHKB Studio prober");
    config.serial_number = Some(embassy_stm32::uid::uid_hex());
    config.max_power = 100;

    static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
    static STATE: StaticCell<State> = StaticCell::new();

    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC.init([0; 256]),
        BOS_DESC.init([0; 256]),
        &mut [],
        CONTROL_BUF.init([0; 64]),
    );
    let class = CdcAcmClass::new(&mut builder, STATE.init(State::new()), 64);
    let mut usb = builder.build();

    let (tx, rx) = class.split();
    let mut con = Console::new(tx, rx);

    join3(
        usb.run(),
        shell::run(&mut con, cause, &mut Diagnostics),
        failsafe::run(USB_DEADLINE),
    )
    .await;
}

/// The prober's commands beyond the common shell: they reconfigure pins, so
/// they belong in an image that owns no keyboard.
struct Diagnostics;

impl Extra for Diagnostics {
    const HELP: &'static [&'static str] = &[
        "+HELP: AT+SURVEY                     every free pin under pull-up and pull-down",
        "+HELP: AT+MATRIX                     live +KEY events; any byte on the port stops it",
        "+HELP: AT+PAIRS                      pull each matrix pin low, list pins that follow",
    ];

    async fn run(&mut self, con: &mut Console<'_>, verb: &str, _args: &[&str]) -> Option<Reply> {
        Some(match verb {
            "SURVEY" => survey(con).await,
            "MATRIX" => matrix_watch(con).await,
            "PAIRS" => pairs(con).await,
            _ => return None,
        })
    }
}

fn all_pins() -> impl Iterator<Item = Pin> {
    [0u8, 1, 2, 3, 7]
        .into_iter()
        .flat_map(|port| (0..16).map(move |pin| Pin { port, pin }))
        .filter(|p| p.exists() && !p.reserved())
}

/// Reads every free pin twice, once under the internal pull-up and once under
/// the pull-down (about 40 kOhm each). A pin that follows both is unconnected
/// or high-impedance; one that stays put has something stronger on it: an
/// external pull resistor (I2C and PS/2 lines idle high) or another chip's
/// output.
async fn survey(con: &mut Console<'_>) -> Reply {
    let mut up = [0u16; 8];
    let mut down = [0u16; 8];
    for (pull, result) in [(Pull::Up, &mut up), (Pull::Down, &mut down)] {
        all_pins().for_each(|p| p.input(pull));
        Timer::after(Duration::from_millis(5)).await;
        for p in all_pins().filter(|p| p.is_high()) {
            result[p.port as usize] |= 1 << p.pin;
        }
    }
    all_pins().for_each(|p| p.release());

    for p in all_pins() {
        let u = up[p.port as usize] >> p.pin & 1;
        let d = down[p.port as usize] >> p.pin & 1;
        let state = match (u, d) {
            (1, 0) => "follows", // free or high-impedance
            (1, 1) => "high",    // external pull-up or driven
            (0, 0) => "low",     // external pull-down, driven, or a pressed key
            _ => "inverted",     // re-run
        };
        out!(
            con,
            "+PIN: pin=P{}{} up={} down={} state={} role={}",
            p.port_letter(),
            p.pin,
            u,
            d,
            state,
            legend::pin_role_code(p)
        );
    }
    Ok(())
}

/// Live matrix events until a byte arrives on the port.
async fn matrix_watch(con: &mut Console<'_>) -> Reply {
    let mut state = [0u16; matrix::ROWS];
    matrix::idle();
    Timer::after(Duration::from_millis(2)).await;
    loop {
        for (row, prev) in state.iter_mut().enumerate() {
            let now = matrix::scan_row(row).await;
            let changed = now ^ *prev;
            *prev = now;
            for col in (0..matrix::COLS).filter(|c| changed >> c & 1 != 0) {
                let edge = if now >> col & 1 != 0 { '+' } else { '-' };
                out!(
                    con,
                    "+KEY: edge={} row={} col={} stock={}",
                    edge,
                    row,
                    col,
                    legend::STOCK_LAYER0[row][col]
                );
            }
        }
        if let Either::First(_) =
            select(con.read_byte(), Timer::after(Duration::from_millis(3))).await
        {
            break;
        }
    }
    matrix::release();
    Ok(())
}

/// Pulls each matrix pin low in turn and reports which others follow. With a
/// key held this shows the diode direction: the stock tables predict that only
/// `row -> column` pairs appear, never `column -> row`.
async fn pairs(con: &mut Console<'_>) -> Reply {
    let pins = || {
        matrix::ROW_PINS
            .iter()
            .chain(matrix::COL_PINS.iter())
            .copied()
    };
    matrix::idle();
    Timer::after(Duration::from_millis(2)).await;
    let mut found = 0;
    for driven in pins() {
        driven.open_drain_low();
        Timer::after(Duration::from_micros(100)).await;
        for sensed in pins().filter(|&q| q != driven && !q.is_high()) {
            found += 1;
            out!(
                con,
                "+PAIR: from=P{}{} to=P{}{}",
                driven.port_letter(),
                driven.pin,
                sensed.port_letter(),
                sensed.pin
            );
        }
        driven.input(Pull::Up);
        Timer::after(Duration::from_micros(100)).await;
    }
    matrix::release();
    out!(con, "+PAIRS: count={}", found);
    Ok(())
}
