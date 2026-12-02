//! `AT+BTSEND`, `AT+BTLISTEN` and `AT+BTQ`: raw access to the nRF52 link on
//! `USART2` (framing and parser: `hhkb-studio-re-proto`; spec:
//! `docs/bt-protocol.md`; tests: `docs/counter-test-protocol.md`).
//!
//! Each command builds the UART, runs, and drops it. Dropping releases
//! `USART2` and returns `PA2`/`PA3` to analog. `PA2` is then parked as an
//! input with pull-up: it is the nRF52's receive line, an idle UART line is
//! high, and a floating one could feed that parser noise between commands.
//! Whether the board has its own pull-up there is not known.

use core::fmt::Write as _;

use embassy_futures::select::{Either, select};
use embassy_stm32::usart::{Config, Error, Uart};
use embassy_stm32::{Peri, peripherals};
use embassy_time::{Duration, Instant, Timer};
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::gpio::{Pin, Pull};
use hhkb_studio_re_board::out;
use hhkb_studio_re_board::shell::Reply;
use hhkb_studio_re_proto::bt;
use hhkb_studio_re_proto::hex::{self, HexError};

use crate::Irqs;

/// The nRF52 link's peripherals, as handed over by `main`.
pub struct BtPins {
    pub usart: Peri<'static, peripherals::USART2>,
    pub tx: Peri<'static, peripherals::PA2>,
    pub rx: Peri<'static, peripherals::PA3>,
    pub tx_dma: Peri<'static, peripherals::DMA1_CH7>,
    pub rx_dma: Peri<'static, peripherals::DMA1_CH6>,
}

/// On drop, holds the nRF52's receive line (`PA2`) at its idle level: an
/// input with pull-up. Dropping the UART leaves the pin in analog mode.
struct ParkTx;

impl Drop for ParkTx {
    fn drop(&mut self) {
        if let Some(tx_pin) = Pin::parse("PA2") {
            tx_pin.input(Pull::Up);
        }
    }
}

const BAUD: u32 = 115_200;
/// Listen window when a command does not give one.
const DEFAULT_LISTEN_MS: u64 = 300;
const MAX_LISTEN_MS: u64 = 60_000;
/// Largest `hex` payload of `AT+BTSEND`, in bytes (a 96-byte console line).
const MAX_TX_BYTES: usize = 40;
/// Largest `hexdata` of `AT+BTQ`, in bytes.
const MAX_DATA_BYTES: usize = 32;
/// Hex bytes per `+BTRX` line.
const LINE_BYTES: usize = 32;
const RING_LEN: usize = 256;

/// Receive ring, DMA-filled. Only `exchange` touches it, and the shell awaits
/// each command before reading the next, so two commands never run at once.
static mut RING: [u8; RING_LEN] = [0; RING_LEN];

/// Runs one of `BTSEND`, `BTLISTEN` or `BTQ`. `verb` is upper case.
pub async fn run(con: &mut Console<'_>, pins: &mut BtPins, verb: &str, args: &[&str]) -> Reply {
    match verb {
        "BTSEND" => send(con, pins, args).await,
        "BTLISTEN" => listen(con, pins, args).await,
        "BTQ" => query(con, pins, args).await,
        _ => Err("unknown BT command"),
    }
}

async fn send(con: &mut Console<'_>, pins: &mut BtPins, args: &[&str]) -> Reply {
    let Some(hex_arg) = args.first().copied() else {
        return Err("usage: AT+BTSEND=<hex>[,<listen_ms>]");
    };
    let listen = listen_ms(args.get(1))?;
    let mut bytes = [0u8; MAX_TX_BYTES];
    let n = hex::parse_hex_bytes(hex_arg, &mut bytes).map_err(hex_error)?;
    exchange(con, pins, &bytes[..n], listen).await
}

async fn listen(con: &mut Console<'_>, pins: &mut BtPins, args: &[&str]) -> Reply {
    if args.is_empty() {
        return Err("usage: AT+BTLISTEN=<ms>");
    }
    let listen = listen_ms(args.first())?;
    exchange(con, pins, &[], listen).await
}

async fn query(con: &mut Console<'_>, pins: &mut BtPins, args: &[&str]) -> Reply {
    if !(2..=3).contains(&args.len()) {
        return Err("usage: AT+BTQ=<cmd>,<sub>[,<hexdata>]");
    }
    let cmd = parse_byte(args[0]).ok_or("cmd must be 00..ff (hex)")?;
    let sub = parse_byte(args[1]).ok_or("sub must be 00..ff (hex)")?;
    let mut data = [0u8; MAX_DATA_BYTES];
    let n = match args.get(2) {
        Some(h) => hex::parse_hex_bytes(h, &mut data).map_err(hex_error)?,
        None => 0,
    };
    let frame = bt::command(cmd, sub, &data[..n]).ok_or("data longer than 32 bytes")?;
    exchange(con, pins, frame.as_bytes(), DEFAULT_LISTEN_MS).await
}

/// Sends `tx` (if any), then prints every byte received for `listen_ms` after
/// the send completes. Any console byte ends the listen early.
async fn exchange(
    con: &mut Console<'_>,
    pins: &mut BtPins,
    tx: &[u8],
    listen_ms: u64,
) -> Reply {
    // Declared first, so it runs after the UART is dropped on every path.
    let park = ParkTx;
    let mut config = Config::default();
    config.baudrate = BAUD;
    let uart = Uart::new(
        pins.usart.reborrow(),
        pins.rx.reborrow(),
        pins.tx.reborrow(),
        pins.tx_dma.reborrow(),
        pins.rx_dma.reborrow(),
        Irqs,
        config,
    )
    .map_err(|_| "USART2 config rejected")?;
    let (mut uart_tx, uart_rx) = uart.split();

    // SAFETY: `RING` is borrowed only here, and only one command runs at a
    // time, so no other reference to it exists.
    let ring_buf = unsafe { &mut *core::ptr::addr_of_mut!(RING) };
    let mut ring = uart_rx.into_ring_buffered(ring_buf);
    // Start receiving before transmitting so an early reply is not lost.
    ring.start_uart();

    if !tx.is_empty() && uart_tx.write(tx).await.is_err() {
        return Err("USART2 TX failed");
    }
    let t0 = Instant::now();
    let end = t0 + Duration::from_millis(listen_ms);

    let mut total = 0usize;
    let mut errors = 0u32;
    let mut last_error = None;
    let mut buf = [0u8; 64];
    loop {
        // The select below polls the UART first; under a continuous stream
        // it would never reach the timer.
        if Instant::now() >= end {
            break;
        }
        let event = select(ring.read(&mut buf), select(con.read_byte(), Timer::at(end))).await;
        match event {
            Either::First(Ok(n)) => {
                let t = t0.elapsed().as_micros();
                for line in buf[..n].chunks(LINE_BYTES) {
                    let mut text: heapless::String<{ LINE_BYTES * 2 }> = heapless::String::new();
                    for b in line {
                        let _ = write!(text, "{b:02X}");
                    }
                    out!(con, "+BTRX: t={} hex={}", t, text);
                }
                total += n;
            }
            Either::First(Err(e)) => {
                // `read` has stopped reception on the error. Restart it before
                // anything slow: the rest of the reply is arriving now, and a
                // console line here would cost about a millisecond of it.
                let _ = ring.start_uart();
                errors += 1;
                last_error = Some(e);
            }
            Either::Second(_) => break,
        }
    }
    if let Some(e) = last_error {
        out!(con, "+BTERR: count={} last={}", errors, error_kind(e));
    }

    // Release USART2 and PA2/PA3 before reporting the end.
    drop(ring);
    drop(uart_tx);
    drop(park);
    out!(con, "+BTDONE: n={}", total);
    Ok(())
}

/// `listen_ms` argument: decimal, default `DEFAULT_LISTEN_MS`, at most 60000.
fn listen_ms(arg: Option<&&str>) -> Result<u64, &'static str> {
    let ms = match arg {
        None => DEFAULT_LISTEN_MS,
        Some(s) => s.parse::<u64>().map_err(|_| "listen_ms must be decimal")?,
    };
    if ms > MAX_LISTEN_MS {
        return Err("listen_ms must be at most 60000");
    }
    Ok(ms)
}

/// A byte value in hex, `0x` optional, as every other console number.
fn parse_byte(s: &str) -> Option<u8> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u8::from_str_radix(h, 16).ok()
}

fn hex_error(e: HexError) -> &'static str {
    match e {
        HexError::Empty => "hex is empty",
        HexError::OddLength => "hex has an odd number of digits",
        HexError::BadChar => "hex has a non-hex character",
        HexError::TooLong => "hex is too long",
    }
}

fn error_kind(e: Error) -> &'static str {
    match e {
        Error::Overrun => "overrun",
        Error::Framing => "framing",
        Error::Noise => "noise",
        Error::Parity => "parity",
        Error::BufferTooLong => "other",
        // embassy_stm32::usart::Error is #[non_exhaustive].
        _ => "other",
    }
}
