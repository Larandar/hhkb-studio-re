//! hhkb-studio-re-prober: a read-mostly diagnostic firmware for the HHKB Studio.
//!
//! It replaces the stock app at 0x08008400, enumerates as a USB serial port
//! (`1209:0001`), and answers AT commands: chip and protection state
//! (`AT+INFO`), flash and RAM reads (`AT+DUMP`: code running from flash may
//! read flash under RDP 1), the matrix (`AT+MATRIX`, `AT+PAIRS`), a pin survey
//! (`AT+SURVEY`), the pad I²C bus (`AT+I2CLEASE`, `AT+SCAN`, `AT+READ`), and
//! the way back into PFU's bootloader (`AT+BOOT`). `AT+PADID` and the
//! `AT+PADBL*` commands read Front Left's registers and drive its bootloader
//! (`AT+PADINTHOLD` holds its INT line low); they never address another pad.
//!
//! Electrically: `AT+LEDTEST` drives `PA14` push-pull and `PA4..PA10`
//! open-drain; its diagnostic steps briefly use push-pull, input and analog
//! states. On exit it leaves `PA4..PA10` open-drain released and returns
//! `PA14` to `AF0` pull-down. `AT+BTSEND`, `AT+BTLISTEN` and `AT+BTQ` own `USART2` (`PA2`/`PA3`)
//! only during the command, and leave `PA2` as an input with pull-up. The other commands use inputs with internal pulls
//! and open-drain outputs held low.
#![no_std]
#![no_main]

mod btprobe;
mod led;
mod legend;
mod padboot;

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_futures::select::{Either, select};
use embassy_stm32::usb::{Driver, InterruptHandler};
use embassy_stm32::{bind_interrupts, peripherals};
use embassy_time::{Duration, Instant, Timer};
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
    USART2 => embassy_stm32::usart::InterruptHandler<peripherals::USART2>;
    DMA1_CHANNEL6 => embassy_stm32::dma::InterruptHandler<peripherals::DMA1_CH6>;
    DMA1_CHANNEL7 => embassy_stm32::dma::InterruptHandler<peripherals::DMA1_CH7>;
});

/// How long the host gets to enumerate the prober before it returns to the
/// bootloader on its own.
const USB_DEADLINE: Duration = Duration::from_secs(20);

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let cause = boot::early();
    let p = embassy_stm32::init(hhkb_studio_re_board::clocks::config());

    let mut diagnostics = Diagnostics {
        bt: btprobe::BtPins {
            usart: p.USART2,
            tx: p.PA2,
            rx: p.PA3,
            tx_dma: p.DMA1_CH7,
            rx_dma: p.DMA1_CH6,
        },
        padboot: padboot::PadBoot::new(),
    };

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
        shell::run(&mut con, cause, &mut diagnostics),
        failsafe::run(USB_DEADLINE),
    )
    .await;
}

/// The prober's commands beyond the common shell: they reconfigure pins, so
/// they belong in an image that owns no keyboard.
struct Diagnostics {
    bt: btprobe::BtPins,
    padboot: padboot::PadBoot,
}

impl Extra for Diagnostics {
    const HELP: &'static [&'static str] = &[
        "+HELP: AT+SURVEY                     every free pin under pull-up and pull-down",
        "+HELP: AT+MATRIX                     live +KEY events; any byte on the port stops it",
        "+HELP: AT+PAIRS                      pull each matrix pin low, list pins that follow",
        "+HELP: AT+WATCH=<p1>[,<p2>...]       live +EDGE on GPIO transitions; any byte stops it",
        "+HELP: AT+LEDTEST=adc               select-node voltage: IDR under IN/ID/IU, ADC in analog window",
        "+HELP: AT+LEDTEST=rail              does PA14 gate every LED supply (6 steps)",
        "+HELP: AT+LEDTEST=sel               select polarity per LED: OZ/OL/PH/IN/[AN]/ID/OL",
        "+HELP: AT+LEDTEST=bright            push-pull HIGH vs open-drain LOW, paired LEDs, per colour",
        "+HELP: AT+LEDTEST=leak              colour-pin leakage with all selects low (AN only with an)",
        "+HELP: AT+LEDTEST=odmux             open-drain 1 ms multiplexed frames (default)",
        "+HELP: AT+LEDTEST=sweep             legacy RGB sweep, no step log",
        "+HELP: AT+LEDTEST=mux               legacy 4-color mux, 2 s",
        "+HELP: AT+LEDTEST=mask              legacy 16-state on/off table",
        "+HELP: AT+LEDTEST=muxmask           legacy 16-state table with 4 colors muxed",
        "+HELP: AT+LEDTEST opts              hold=<500..30000>,gap=<500..10000>,manual,loop,an,power=usb|usbbat|bat",
        "+HELP: AT+BTSEND=<hex>[,<listen_ms>] send up to 40 bytes on USART2, then listen (default 300 ms)",
        "+HELP: AT+BTLISTEN=<ms>             listen on USART2 only",
        "+HELP: AT+BTQ=<cmd>,<sub>[,<hexdata>] build and send one FD command frame (hex)",
        "+HELP: AT+PADID=<addr>              read regs 0x00..0x1f, patient bus (needs a lease)",
        "+HELP: AT+PADBLENTER=09[,resume]    Front Left: 0xAA entry (unless resume), Enter Bootloader",
        "+HELP: AT+PADBLDATA=<off>,<hex>     stage up to 32 bytes of the 64-byte row buffer",
        "+HELP: AT+PADBLPROG=09,<row>,<cks>  Send Data + Program Row + Verify Row (rows 4a..ff)",
        "+HELP: AT+PADBLVERIFY=09,<row>      Verify Row checksum (read-only)",
        "+HELP: AT+PADBLSIZE=09 | AT+PADBLCSUM=09 | AT+PADBLMETA=09   Get Flash Size / Verify Checksum / Get Metadata",
        "+HELP: AT+PADBLEXIT=09              Exit Bootloader (validates, then runs the app)",
        "+HELP: AT+PADINTHOLD=09,<ms>        hold PB3 low 1000..10000 ms (custom-image pin escape)",
    ];

    async fn run(&mut self, con: &mut Console<'_>, verb: &str, args: &[&str]) -> Option<Reply> {
        Some(match verb {
            "SURVEY" => survey(con).await,
            "MATRIX" => matrix_watch(con).await,
            "PAIRS" => pairs(con).await,
            "WATCH" => pin_watch(con, args).await,
            "LEDTEST" => led::test(con, args).await,
            "BTSEND" | "BTLISTEN" | "BTQ" => btprobe::run(con, &mut self.bt, verb, args).await,
            "PADID" | "PADBLENTER" | "PADBLDATA" | "PADBLPROG" | "PADBLVERIFY" | "PADBLSIZE"
            | "PADBLCSUM" | "PADBLMETA" | "PADBLEXIT" | "PADINTHOLD" => {
                self.padboot.run(con, verb, args).await
            }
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

/// Watches up to 8 non-reserved pins as floating inputs (preserving external
/// pull-ups) and emits `+EDGE` on every transition until a byte arrives.
async fn pin_watch(con: &mut Console<'_>, args: &[&str]) -> Reply {
    if args.is_empty() {
        return Err("usage: AT+WATCH=<pin1>[,<pin2>...]  (up to 8 pins, e.g. PB0,PB1,PB2,PB3)");
    }
    let mut pins: heapless::Vec<Pin, 8> = heapless::Vec::new();
    for &s in args {
        let Some(p) = Pin::parse(s) else {
            return Err("invalid pin name (expected e.g. PB0)");
        };
        if p.reserved() {
            return Err("cannot watch reserved pin (USB/SWD/HSE)");
        }
        let _ = pins.push(p);
    }

    let mut state = [false; 8];
    for (i, &p) in pins.iter().enumerate() {
        p.input(Pull::None);
        state[i] = p.is_high();
    }
    Timer::after(Duration::from_millis(1)).await;
    for (i, &p) in pins.iter().enumerate() {
        state[i] = p.is_high();
        out!(
            con,
            "+WATCH: ms=0 pin=P{}{} val={}",
            p.port_letter(),
            p.pin,
            state[i] as u8
        );
    }

    let start = Instant::now();
    loop {
        let elapsed = start.elapsed().as_millis();
        for (i, &p) in pins.iter().enumerate() {
            let now = p.is_high();
            if now != state[i] {
                state[i] = now;
                out!(
                    con,
                    "+EDGE: ms={} pin=P{}{} val={}",
                    elapsed,
                    p.port_letter(),
                    p.pin,
                    now as u8
                );
            }
        }
        if let Either::First(_) =
            select(con.read_byte(), Timer::after(Duration::from_millis(1))).await
        {
            break;
        }
    }

    for &p in &pins {
        p.release();
    }
    Ok(())
}
