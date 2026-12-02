//! Line-oriented text console over USB CDC-ACM: the transport under the AT
//! shell (`shell`), shared by the prober and the RMK image.

use embassy_stm32::peripherals::USB;
use embassy_stm32::usb::Driver;
use embassy_time::{Duration, with_timeout};
use embassy_usb::class::cdc_acm::{Receiver, Sender};

type Tx<'d> = Sender<'d, Driver<'d, USB>>;
type Rx<'d> = Receiver<'d, Driver<'d, USB>>;

pub const LINE_MAX: usize = 96;

pub struct Console<'d> {
    tx: Tx<'d>,
    rx: Rx<'d>,
    line: heapless::String<LINE_MAX>,
    pending: heapless::Vec<u8, 64>,
    /// The last line did not go out in full; a fragment may be queued.
    cut: bool,
}

/// Longest wait for the host to take one line. A host that reads at all
/// takes a packet within a few milliseconds.
pub const LINE_TIMEOUT: Duration = Duration::from_millis(250);

/// Formats one line and sends it. Output that does not fit is truncated.
#[macro_export]
macro_rules! out {
    ($con:expr, $($arg:tt)*) => {{
        let mut s: $crate::__heapless::String<160> = $crate::__heapless::String::new();
        let _ = core::fmt::Write::write_fmt(&mut s, core::format_args!($($arg)*));
        $con.line(&s).await;
    }};
}

impl<'d> Console<'d> {
    pub fn new(tx: Tx<'d>, rx: Rx<'d>) -> Self {
        Self {
            tx,
            rx,
            line: heapless::String::new(),
            pending: heapless::Vec::new(),
            cut: false,
        }
    }

    pub async fn wait_connection(&mut self) {
        self.rx.wait_connection().await;
        self.line.clear();
        self.pending.clear();
    }

    /// Sends text followed by CR LF. Errors (host gone) are dropped: the
    /// reader notices the disconnect. A host that has stopped reading costs
    /// at most [`LINE_TIMEOUT`] and loses the line: a command must never
    /// hang on its output, least of all while it holds the pad bus.
    pub async fn line(&mut self, text: &str) {
        let _ = self.try_line(text, LINE_TIMEOUT).await;
    }

    /// Like `line`, but never waits longer than `timeout` for the whole line.
    /// `false` when the line did not go out in full: endpoint disabled (bus
    /// reset), or no host taking packets (unplugged without VBUS sensing,
    /// suspended, port not open). A line cut short may leave its first packet
    /// queued on the endpoint; the next line that does go out follows it.
    pub async fn try_line(&mut self, text: &str, timeout: Duration) -> bool {
        // End a fragment left queued by a line that was cut short, so this
        // line does not arrive glued to it.
        let cut = self.cut;
        let send = async {
            (!cut || self.write(b"\r\n").await)
                && self.write(text.as_bytes()).await
                && self.write(b"\r\n").await
        };
        let sent = with_timeout(timeout, send).await.unwrap_or(false);
        self.cut = !sent;
        sent
    }

    /// `false` on the first packet the endpoint refuses. Cancel-safe at packet
    /// granularity: a dropped `write_packet` has queued nothing.
    async fn write(&mut self, bytes: &[u8]) -> bool {
        // 63, not 64: a full-size packet would need a zero-length one after it.
        for chunk in bytes.chunks(63) {
            if self.tx.write_packet(chunk).await.is_err() {
                return false;
            }
        }
        true
    }

    /// Next received byte, or `None` when the host disconnects.
    pub async fn read_byte(&mut self) -> Option<u8> {
        while self.pending.is_empty() {
            let mut buf = [0u8; 64];
            let n = self.rx.read_packet(&mut buf).await.ok()?;
            // Stored reversed so `pop` yields bytes in arrival order.
            for &b in buf[..n].iter().rev() {
                let _ = self.pending.push(b);
            }
        }
        self.pending.pop()
    }

    /// Reads up to a line terminator. `None` when the host disconnects.
    pub async fn read_line(&mut self) -> Option<heapless::String<LINE_MAX>> {
        loop {
            match self.read_byte().await? {
                b @ (b'\r' | b'\n') => {
                    if !self.line.is_empty() {
                        // CR LF sent as one write: drop the LF now, or a
                        // command that stops on any byte would take it as
                        // its stop byte. A lone LF sent later still stops.
                        if b == b'\r' && self.pending.last() == Some(&b'\n') {
                            self.pending.pop();
                        }
                        return Some(core::mem::take(&mut self.line));
                    }
                }
                b if b.is_ascii_graphic() || b == b' ' => {
                    let _ = self.line.push(b as char);
                }
                _ => {}
            }
        }
    }
}
