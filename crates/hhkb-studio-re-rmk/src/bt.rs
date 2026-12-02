//! Bluetooth host link: the async `USART2` transport between the STM32 and the
//! nRF52 (`PA2` TX, `PA3` RX, 115200 8N1, no flow control).
//!
//! The wire codec lives in `hhkb-studio-re-proto`; see `docs/bt-protocol.md`.
//! TX frames start with `0xFD`, RX frames with `0xFA`, and battery values are
//! in centivolts. HID senders are not wired to the RMK reports in this
//! iteration: the proto crate's encoders are ready for them.
//!
//! The RX half is a ring-buffered DMA reader that owns the frame parser. The
//! presence task owns the TX half and is the only sender. The frame that
//! answers the outstanding command signals `ACK`, which completes `send_command`.
//! Status and the last 16 frames live in `STATUS`, read by `AT+BTSTAT`.

use core::cell::RefCell;
use core::fmt::{self, Display};

use cortex_m::interrupt::Mutex;
use embassy_futures::join::join;
use embassy_stm32::mode::Async;
use embassy_stm32::usart::{self, DataBits, Parity, RingBufferedUartRx, StopBits, Uart, UartTx};
use embassy_stm32::{Peri, peripherals};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use hhkb_studio_re_proto::bt::{self, ACK_TIMEOUT_MS, Inbound, RxEvent, RxParser, cmd};
use static_cell::StaticCell;

use crate::Irqs;

/// Nominal link baud rate (8N1, no hardware flow control).
const BAUDRATE: u32 = 115_200;

/// Bytes of each frame kept in the event log.
const LOG_BYTES: usize = 12;

/// Frames kept in the event log.
const LOG_EVENTS: usize = 16;

/// Delay after boot before the first query, so the nRF52 can finish booting.
const BOOT_DELAY: Duration = Duration::from_millis(1000);

/// Interval between address queries while the nRF52 has not answered.
const RETRY_INTERVAL: Duration = Duration::from_millis(1000);

/// Address queries sent after the first one, before staying passive.
const MAX_RETRIES: u8 = 10;

/// Signalled by the RX task for every frame or dropped event.
static ACK: Signal<CriticalSectionRawMutex, ()> = Signal::new();

static RX_BUF: StaticCell<[u8; 256]> = StaticCell::new();

static STATUS: Mutex<RefCell<Status>> = Mutex::new(RefCell::new(Status::new()));

/// Errors from [`send_command`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The nRF52 has not announced itself; only the presence queries are sent.
    NotPresent,
    /// The nRF52 did not acknowledge within `ACK_TIMEOUT_MS`.
    Timeout,
    /// The command could not be encoded.
    Encode,
    /// The `USART2` write failed.
    Uart,
}

/// Last known nRF52 link state, from its advertising and connection frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Unknown,
    FastAdvertising,
    SlowAdvertising,
    Connected,
    Disconnected,
}

impl Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "?",
            Self::FastAdvertising => "fast_adv",
            Self::SlowAdvertising => "slow_adv",
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
        })
    }
}

/// One logged frame: the raw bytes seen at the time of the event.
#[derive(Debug, Clone, Copy)]
pub struct Event {
    pub t_ms: u32,
    /// `true` for a transmitted frame, `false` for a received one.
    pub tx: bool,
    /// Valid bytes in `bytes`.
    pub len: u8,
    pub bytes: [u8; LOG_BYTES],
}

impl Event {
    const EMPTY: Self = Self {
        t_ms: 0,
        tx: false,
        len: 0,
        bytes: [0; LOG_BYTES],
    };
}

/// Link state and counters, copied out of the critical section for printing.
#[derive(Debug, Clone, Copy)]
pub struct Status {
    pub present: bool,
    pub version: Option<[u8; 4]>,
    /// `(cmd, sub)` of the command whose answer is being waited for.
    awaiting: Option<(u8, u8)>,
    pub addr: Option<[u8; 6]>,
    pub paired: Option<u8>,
    pub link: Link,
    pub tx_cmds: u32,
    pub acks: u32,
    pub ack_timeouts: u32,
    pub ack_max_ms: u32,
    pub rx_frames: u32,
    pub rx_resets: u32,
    pub batt_req: u32,
    log: [Event; LOG_EVENTS],
    log_next: usize,
    log_len: usize,
}

impl Status {
    const fn new() -> Self {
        Self {
            present: false,
            version: None,
            awaiting: None,
            addr: None,
            paired: None,
            link: Link::Unknown,
            tx_cmds: 0,
            acks: 0,
            ack_timeouts: 0,
            ack_max_ms: 0,
            rx_frames: 0,
            rx_resets: 0,
            batt_req: 0,
            log: [Event::EMPTY; LOG_EVENTS],
            log_next: 0,
            log_len: 0,
        }
    }

    /// The logged frames, oldest first.
    pub fn log(&self) -> impl Iterator<Item = &Event> {
        let start = (self.log_next + LOG_EVENTS - self.log_len) % LOG_EVENTS;
        (0..self.log_len).map(move |i| &self.log[(start + i) % LOG_EVENTS])
    }

    fn push_event(&mut self, tx: bool, data: &[u8]) {
        let len = data.len().min(LOG_BYTES);
        let mut bytes = [0u8; LOG_BYTES];
        bytes[..len].copy_from_slice(&data[..len]);
        self.log[self.log_next] = Event {
            t_ms: Instant::now().as_millis() as u32,
            tx,
            len: len as u8,
            bytes,
        };
        self.log_next = (self.log_next + 1) % LOG_EVENTS;
        self.log_len = (self.log_len + 1).min(LOG_EVENTS);
    }
}

/// Copy of the current status, for printing outside the critical section.
pub fn snapshot() -> Status {
    cortex_m::interrupt::free(|cs| *STATUS.borrow(cs).borrow())
}

fn with_status<R>(f: impl FnOnce(&mut Status) -> R) -> R {
    cortex_m::interrupt::free(|cs| f(&mut STATUS.borrow(cs).borrow_mut()))
}

/// Peripherals the link uses, built in `main`.
pub struct BtHardware {
    pub usart2: Peri<'static, peripherals::USART2>,
    /// `PA3`.
    pub rx: Peri<'static, peripherals::PA3>,
    /// `PA2`.
    pub tx: Peri<'static, peripherals::PA2>,
    pub tx_dma: Peri<'static, peripherals::DMA1_CH7>,
    pub rx_dma: Peri<'static, peripherals::DMA1_CH6>,
}

/// Run the link forever: the RX task and the presence task.
pub async fn run(hw: BtHardware) -> ! {
    let mut cfg = usart::Config::default();
    cfg.baudrate = BAUDRATE;
    cfg.data_bits = DataBits::DataBits8;
    cfg.parity = Parity::ParityNone;
    cfg.stop_bits = StopBits::STOP1;
    let uart = Uart::new(
        hw.usart2,
        hw.rx,
        hw.tx,
        hw.tx_dma,
        hw.rx_dma,
        Irqs,
        cfg,
    )
    .unwrap();
    let (tx, rx) = uart.split();
    let rx = rx.into_ring_buffered(RX_BUF.init([0; 256]));
    join(rx_task(rx), presence_task(tx)).await;
    loop {}
}

async fn rx_task(mut rx: RingBufferedUartRx<'static>) {
    let mut parser = RxParser::new();
    let mut chunk = [0u8; 64];
    // The last bytes received, and how many arrived since the last event.
    let mut tail = [0u8; LOG_BYTES];
    let mut since = 0usize;
    loop {
        let n = match rx.read(&mut chunk).await {
            Ok(n) => n,
            Err(_) => {
                parser.reset();
                with_status(|s| s.rx_resets += 1);
                continue;
            }
        };
        for &byte in &chunk[..n] {
            tail.copy_within(1.., 0);
            tail[LOG_BYTES - 1] = byte;
            since = since.saturating_add(1);
            // No inter-byte timeout here: the bytes were received earlier
            // by DMA, so the time between two `feed` calls is executor
            // latency, not a gap on the wire. The length byte and the reset
            // on a UART error frame the stream.
            let Some(event) = parser.feed_at(0, byte) else {
                continue;
            };
            let raw = &tail[LOG_BYTES - since.min(LOG_BYTES)..];
            on_rx(event, raw);
            since = 0;
        }
    }
}

fn on_rx(event: RxEvent, raw: &[u8]) {
    // Only the frame that answers the outstanding command completes it;
    // link-state and battery-request frames arrive unasked.
    let answered = with_status(|s| {
        s.rx_frames += 1;
        s.push_event(false, raw);
        let mut answered = false;
        if let RxEvent::Frame(inbound) = event {
            // Any decoded frame shows the nRF52 is running, asked for or not.
            s.present = true;
            if let Some((c, sub)) = s.awaiting {
                if inbound.answers(c, sub) {
                    s.awaiting = None;
                    answered = true;
                }
            }
            match inbound {
                Inbound::Address(addr) => {
                    s.present = true;
                    s.addr = Some(addr.0);
                }
                Inbound::Version(version) => s.version = Some(version),
                Inbound::PairedSlots(mask) => s.paired = Some(mask),
                Inbound::FastAdvertising => s.link = Link::FastAdvertising,
                Inbound::SlowAdvertising => s.link = Link::SlowAdvertising,
                Inbound::Connected(_) => s.link = Link::Connected,
                Inbound::Disconnected => s.link = Link::Disconnected,
                // Battery reporting waits for test BT-4 to settle the unit.
                Inbound::BatteryRequest => s.batt_req += 1,
                _ => {}
            }
        }
        answered
    });
    if answered {
        ACK.signal(());
    }
}

fn is_present() -> bool {
    with_status(|s| s.present)
}

/// Send one command and wait for the nRF52's answer.
///
/// Before the nRF52 has announced itself, only the version and address queries
/// go out. The frame is written in full with no timeout: the nRF52 parser has no
/// resync, so an aborted frame would corrupt the stream. Only the wait for the
/// answer is bounded.
async fn send_command(
    tx: &mut UartTx<'static, Async>,
    cmd_id: u8,
    sub: u8,
    data: &[u8],
) -> Result<(), LinkError> {
    let query = (cmd_id, sub) == cmd::QUERY_VERSION || (cmd_id, sub) == cmd::QUERY_ADDRESS;
    if !is_present() && !query {
        return Err(LinkError::NotPresent);
    }
    let frame = bt::command(cmd_id, sub, data).ok_or(LinkError::Encode)?;
    let bytes = frame.as_bytes();

    ACK.reset();
    with_status(|s| s.awaiting = (cmd_id != 5).then_some((cmd_id, sub)));
    let started = Instant::now();
    tx.write(bytes).await.map_err(|_| LinkError::Uart)?;
    with_status(|s| {
        s.tx_cmds += 1;
        s.push_event(true, bytes);
    });

    // Command 5 is sent without waiting for an answer.
    if cmd_id == 5 {
        return Ok(());
    }
    match with_timeout(Duration::from_millis(ACK_TIMEOUT_MS), ACK.wait()).await {
        Ok(()) => {
            let ms = started.elapsed().as_millis() as u32;
            with_status(|s| {
                s.acks += 1;
                s.ack_max_ms = s.ack_max_ms.max(ms);
            });
            Ok(())
        }
        Err(_) => {
            with_status(|s| {
                s.awaiting = None;
                s.ack_timeouts += 1;
            });
            Err(LinkError::Timeout)
        }
    }
}

/// Probe the nRF52 after boot, then query its paired slots once it answers.
async fn presence_task(mut tx: UartTx<'static, Async>) {
    Timer::after(BOOT_DELAY).await;
    let _ = send_command(&mut tx, cmd::QUERY_VERSION.0, cmd::QUERY_VERSION.1, &[]).await;
    let _ = send_command(&mut tx, cmd::QUERY_ADDRESS.0, cmd::QUERY_ADDRESS.1, &[]).await;

    let mut retries = 0u8;
    while !is_present() && retries < MAX_RETRIES {
        Timer::after(RETRY_INTERVAL).await;
        if is_present() {
            break;
        }
        retries += 1;
        let _ = send_command(&mut tx, cmd::QUERY_ADDRESS.0, cmd::QUERY_ADDRESS.1, &[]).await;
    }

    // An nRF52 that was asleep through the retries shows itself later with a
    // frame of its own (link state, battery request).
    while !is_present() {
        Timer::after(RETRY_INTERVAL).await;
    }
    {
        if with_status(|s| s.addr.is_none()) {
            let _ = send_command(&mut tx, cmd::QUERY_ADDRESS.0, cmd::QUERY_ADDRESS.1, &[]).await;
        }
        // The nRF52 may have been too early in its boot for the first version query.
        if with_status(|s| s.version.is_none()) {
            let _ = send_command(&mut tx, cmd::QUERY_VERSION.0, cmd::QUERY_VERSION.1, &[]).await;
        }
        let _ = send_command(
            &mut tx,
            cmd::QUERY_PAIRED_SLOTS.0,
            cmd::QUERY_PAIRED_SLOTS.1,
            &[],
        )
        .await;
    }
    // Keep the transmitter: dropping it would return `PA2` to analog and
    // leave the nRF52's receive line floating.
    let _tx = tx;
    core::future::pending::<()>().await
}
