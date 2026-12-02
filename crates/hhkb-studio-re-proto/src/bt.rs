//! STM32 <-> nRF52 Bluetooth host link (`USART2`): frame encoders for the
//! STM32 -> nRF direction and a parser for the nRF -> STM32 direction.
//! Wire format and rationale: `docs/bt-protocol.md`.

use core::fmt;

/// Sync byte of frames the STM32 sends.
pub const TX_SYNC: u8 = 0xFD;
/// Sync byte of frames the nRF sends.
pub const RX_SYNC: u8 = 0xFA;
/// Largest legal `len` field in an inbound frame.
pub const MAX_RX_LEN: u8 = 64;
/// A gap longer than this between inbound bytes abandons a partial frame.
pub const INTER_BYTE_TIMEOUT_US: u64 = 5000;
/// How long to wait for any inbound frame after a command.
pub const ACK_TIMEOUT_MS: u64 = 200;
/// Battery value the STM32 sends in place of a measurement on external power.
pub const BATTERY_EXTERNAL_POWER_CV: u16 = 600;

/// `(cmd, sub)` pairs of the STM32 -> nRF command type.
pub mod cmd {
    pub const QUERY_VERSION: (u8, u8) = (0x03, 0x00);
    pub const QUERY_ADDRESS: (u8, u8) = (0x04, 0x00);
    pub const QUERY_PAIRED_SLOTS: (u8, u8) = (0x06, 0x05);
    pub const BATTERY: (u8, u8) = (0x06, 0x06);
}

/// One encoded STM32 -> nRF frame. At most 40 bytes on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    buf: [u8; 40],
    len: usize,
}

impl Frame {
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// Builds `[FD, 1 + payload.len(), ty, payload...]`. Callers keep the payload
/// within 37 bytes.
fn frame(ty: u8, payload: &[u8]) -> Frame {
    let mut buf = [0u8; 40];
    buf[0] = TX_SYNC;
    buf[1] = 1 + payload.len() as u8;
    buf[2] = ty;
    buf[3..3 + payload.len()].copy_from_slice(payload);
    Frame {
        buf,
        len: 3 + payload.len(),
    }
}

/// Keyboard report, type `0x01`. Byte 1 is always sent as `0`, as stock does.
pub fn keyboard(mut report: [u8; 8]) -> Frame {
    report[1] = 0;
    frame(0x01, &report)
}

/// Mouse report, type `0x02`.
pub fn mouse(report: [u8; 5]) -> Frame {
    frame(0x02, &report)
}

/// Consumer usage, type `0x03`, little-endian.
pub fn consumer(usage: u16) -> Frame {
    frame(0x03, &usage.to_le_bytes())
}

/// Raw / VIA report, type `0x05`, always 32 bytes.
pub fn raw_hid(report: [u8; 32]) -> Frame {
    frame(0x05, &report)
}

/// System usage, type `0x06`, little-endian.
pub fn system(usage: u16) -> Frame {
    frame(0x06, &usage.to_le_bytes())
}

/// Command frame, type `0x04`. `None` when `data` exceeds 32 bytes.
pub fn command(cmd: u8, sub: u8, data: &[u8]) -> Option<Frame> {
    if data.len() > 32 {
        return None;
    }
    let mut payload = [0u8; 34];
    payload[0] = cmd;
    payload[1] = sub;
    payload[2..2 + data.len()].copy_from_slice(data);
    Some(frame(0x04, &payload[..2 + data.len()]))
}

pub fn query_version() -> Frame {
    let (c, s) = cmd::QUERY_VERSION;
    frame(0x04, &[c, s])
}

pub fn query_address() -> Frame {
    let (c, s) = cmd::QUERY_ADDRESS;
    frame(0x04, &[c, s])
}

pub fn query_paired_slots() -> Frame {
    let (c, s) = cmd::QUERY_PAIRED_SLOTS;
    frame(0x04, &[c, s])
}

/// Battery report in centivolts (`412` = 4.12 V), big-endian.
pub fn battery_centivolts(cv: u16) -> Frame {
    let (c, s) = cmd::BATTERY;
    let [hi, lo] = cv.to_be_bytes();
    frame(0x04, &[c, s, hi, lo])
}

/// A Bluetooth address, stored least significant byte first (`a0..a5`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BtAddr(pub [u8; 6]);

impl fmt::Display for BtAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in (0..6).rev() {
            if i != 5 {
                f.write_str(":")?;
            }
            write!(f, "{:02X}", self.0[i])?;
        }
        Ok(())
    }
}

/// A decoded nRF -> STM32 frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inbound {
    /// `cmd 2`: status. `len` is the frame's `len` byte; `data` holds up to
    /// 8 bytes after `cmd`, zero-filled.
    Status { len: u8, data: [u8; 8] },
    Version([u8; 4]),
    Address(BtAddr),
    /// `cmd 5`: `1` = passcode entry, `0` = exit.
    Passcode(u8),
    FastAdvertising,
    SlowAdvertising,
    /// `cmd 6` sub `2` or `3`.
    Connected(u8),
    Disconnected,
    /// `cmd 6` sub `5`: bit 0 = slot 1.
    PairedSlots(u8),
    BatteryRequest,
    /// `cmd 6`, any other sub.
    Link(u8),
    /// `cmd 7`: DUT result.
    Dut([u8; 2]),
    Rssi(i8),
    /// Type `0x05`: raw / VIA report.
    Raw([u8; 32]),
    Unknown { cmd: u8, len: u8 },
}

impl Inbound {
    /// True if this frame is the answer to the command `(c, sub)`. Link
    /// state and battery requests arrive unasked and answer nothing.
    pub fn answers(&self, c: u8, sub: u8) -> bool {
        match *self {
            Inbound::Status { .. } => c == 2,
            Inbound::Version(_) => c == 3,
            Inbound::Address(_) => c == 4,
            Inbound::Passcode(_) => c == 5,
            Inbound::PairedSlots(_) => (c, sub) == cmd::QUERY_PAIRED_SLOTS,
            Inbound::Link(s) => c == 6 && s == sub,
            Inbound::Dut(_) => c == 7,
            Inbound::Rssi(_) => c == 8,
            Inbound::Unknown { cmd, .. } => cmd == c,
            Inbound::FastAdvertising
            | Inbound::SlowAdvertising
            | Inbound::Connected(_)
            | Inbound::Disconnected
            | Inbound::BatteryRequest
            | Inbound::Raw(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RxEvent {
    Frame(Inbound),
    /// A frame of a type the parser does not decode.
    Dropped { ty: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    WaitSync,
    WaitLen,
    Body,
}

/// Byte-at-a-time parser for nRF -> STM32 frames.
#[derive(Clone, Debug)]
pub struct RxParser {
    state: State,
    /// `len` byte of the frame in progress.
    len: u8,
    /// Type and payload of the frame in progress.
    buf: [u8; 64],
    pos: usize,
    last_byte_us: u64,
}

impl Default for RxParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RxParser {
    pub const fn new() -> Self {
        Self {
            state: State::WaitSync,
            len: 0,
            buf: [0; 64],
            pos: 0,
            last_byte_us: 0,
        }
    }

    /// True when no frame is in progress.
    pub fn is_idle(&self) -> bool {
        self.state == State::WaitSync
    }

    pub fn reset(&mut self) {
        self.state = State::WaitSync;
        self.len = 0;
        self.pos = 0;
    }

    /// Feeds one byte, first discarding a partial frame if the previous byte
    /// arrived more than `INTER_BYTE_TIMEOUT_US` ago.
    pub fn feed_at(&mut self, now_us: u64, byte: u8) -> Option<RxEvent> {
        if !self.is_idle() && now_us.saturating_sub(self.last_byte_us) > INTER_BYTE_TIMEOUT_US {
            self.reset();
        }
        self.last_byte_us = now_us;
        self.feed(byte)
    }

    /// Feeds one byte with no inter-byte timeout.
    pub fn feed(&mut self, byte: u8) -> Option<RxEvent> {
        match self.state {
            State::WaitSync => {
                if byte == RX_SYNC {
                    self.state = State::WaitLen;
                }
                None
            }
            State::WaitLen => {
                if byte == 0 || byte > MAX_RX_LEN {
                    // A sync byte is also a valid start of the next frame.
                    self.reset();
                    if byte == RX_SYNC {
                        self.state = State::WaitLen;
                    }
                } else {
                    self.len = byte;
                    self.pos = 0;
                    self.state = State::Body;
                }
                None
            }
            State::Body => {
                self.buf[self.pos] = byte;
                self.pos += 1;
                if self.pos < self.len as usize {
                    return None;
                }
                let event = decode_frame(&self.buf, self.len);
                self.reset();
                Some(event)
            }
        }
    }
}

/// Decodes a complete frame: `buf[0]` is the type, `buf[1..len]` the payload.
fn decode_frame(buf: &[u8; 64], len: u8) -> RxEvent {
    let ty = buf[0];
    let p = &buf[1..len as usize];
    match ty {
        0x04 if !p.is_empty() => RxEvent::Frame(decode_command(len, p)),
        0x05 if p.len() == 32 => {
            let mut raw = [0u8; 32];
            raw.copy_from_slice(p);
            RxEvent::Frame(Inbound::Raw(raw))
        }
        _ => RxEvent::Dropped { ty },
    }
}

/// `p` is the type `0x04` payload: `p[0]` is the command.
fn decode_command(len: u8, p: &[u8]) -> Inbound {
    let cmd = p[0];
    let n = p.len();
    let unknown = Inbound::Unknown {
        cmd,
        len: n as u8,
    };
    match cmd {
        2 => {
            let mut data = [0u8; 8];
            let k = (n - 1).min(8);
            data[..k].copy_from_slice(&p[1..1 + k]);
            Inbound::Status { len, data }
        }
        3 if n >= 5 => Inbound::Version([p[1], p[2], p[3], p[4]]),
        4 if n >= 7 => Inbound::Address(BtAddr([p[1], p[2], p[3], p[4], p[5], p[6]])),
        5 if n >= 2 => Inbound::Passcode(p[1]),
        6 if n >= 2 => match p[1] {
            0 => Inbound::FastAdvertising,
            1 => Inbound::SlowAdvertising,
            sub @ (2 | 3) => Inbound::Connected(sub),
            4 => Inbound::Disconnected,
            // Only sub 5 carries a meaningful third byte; for others it is stale.
            5 if n >= 3 => Inbound::PairedSlots(p[2] & 0x0F),
            5 => unknown,
            6 => Inbound::BatteryRequest,
            sub => Inbound::Link(sub),
        },
        7 if n >= 3 => Inbound::Dut([p[1], p[2]]),
        8 if n >= 2 => Inbound::Rssi(p[1] as i8),
        _ => unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(parser: &mut RxParser, bytes: &[u8]) -> std::vec::Vec<RxEvent> {
        bytes.iter().filter_map(|&b| parser.feed(b)).collect()
    }

    fn one(bytes: &[u8]) -> RxEvent {
        let mut p = RxParser::new();
        let events = feed_all(&mut p, bytes);
        assert_eq!(events.len(), 1, "events: {events:?}");
        events[0]
    }

    const VERSION: [u8; 8] = [0xFA, 0x06, 0x04, 0x03, 0x30, 0x32, 0x30, 0x31];

    #[test]
    fn encode_query_vectors() {
        assert_eq!(query_version().as_bytes(), &[0xFD, 0x03, 0x04, 0x03, 0x00]);
        assert_eq!(query_address().as_bytes(), &[0xFD, 0x03, 0x04, 0x04, 0x00]);
        assert_eq!(
            query_paired_slots().as_bytes(),
            &[0xFD, 0x03, 0x04, 0x06, 0x05]
        );
    }

    #[test]
    fn encode_battery_vectors() {
        assert_eq!(
            battery_centivolts(412).as_bytes(),
            &[0xFD, 0x05, 0x04, 0x06, 0x06, 0x01, 0x9C]
        );
        assert_eq!(
            battery_centivolts(BATTERY_EXTERNAL_POWER_CV).as_bytes(),
            &[0xFD, 0x05, 0x04, 0x06, 0x06, 0x02, 0x58]
        );
    }

    #[test]
    fn encode_keyboard_forces_byte_one_to_zero() {
        let f = keyboard([0x02, 0x55, 0x04, 0, 0, 0, 0, 0]);
        assert_eq!(
            f.as_bytes(),
            &[0xFD, 0x09, 0x01, 0x02, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn encode_consumer_and_system() {
        assert_eq!(consumer(0x00E9).as_bytes(), &[0xFD, 0x03, 0x03, 0xE9, 0x00]);
        assert_eq!(system(0x0081).as_bytes(), &[0xFD, 0x03, 0x06, 0x81, 0x00]);
    }

    #[test]
    fn encode_mouse() {
        assert_eq!(
            mouse([1, 2, 3, 4, 5]).as_bytes(),
            &[0xFD, 0x06, 0x02, 0x01, 0x02, 0x03, 0x04, 0x05]
        );
    }

    #[test]
    fn encode_raw_hid() {
        let f = raw_hid([0xAA; 32]);
        assert_eq!(f.as_bytes().len(), 35);
        assert_eq!(&f.as_bytes()[..3], &[0xFD, 0x21, 0x05]);
    }

    #[test]
    fn encode_command_limits() {
        assert_eq!(
            command(0x04, 0x00, &[]).unwrap().as_bytes(),
            &[0xFD, 0x03, 0x04, 0x04, 0x00]
        );
        assert!(command(0x04, 0x00, &[0; 32]).is_some());
        assert!(command(0x04, 0x00, &[0; 33]).is_none());
    }

    #[test]
    fn decode_version() {
        assert_eq!(one(&VERSION), RxEvent::Frame(Inbound::Version(*b"0201")));
    }

    #[test]
    fn decode_address_display() {
        let f = [0xFA, 0x08, 0x04, 0x04, 0x11, 0x22, 0x33, 0x44, 0x55, 0xC6];
        let RxEvent::Frame(Inbound::Address(addr)) = one(&f) else {
            panic!("not an address");
        };
        assert_eq!(addr.to_string(), "C6:55:44:33:22:11");
    }

    #[test]
    fn decode_paired_slots() {
        assert_eq!(
            one(&[0xFA, 0x04, 0x04, 0x06, 0x05, 0x05]),
            RxEvent::Frame(Inbound::PairedSlots(0b0101))
        );
    }

    #[test]
    fn decode_battery_request() {
        assert_eq!(
            one(&[0xFA, 0x04, 0x04, 0x06, 0x06, 0x7E]),
            RxEvent::Frame(Inbound::BatteryRequest)
        );
    }

    #[test]
    fn decode_connected_and_disconnected() {
        assert_eq!(
            one(&[0xFA, 0x04, 0x04, 0x06, 0x02, 0x99]),
            RxEvent::Frame(Inbound::Connected(2))
        );
        assert_eq!(
            one(&[0xFA, 0x04, 0x04, 0x06, 0x04, 0x00]),
            RxEvent::Frame(Inbound::Disconnected)
        );
    }

    #[test]
    fn decode_advertising_and_link() {
        assert_eq!(
            one(&[0xFA, 0x03, 0x04, 0x06, 0x00]),
            RxEvent::Frame(Inbound::FastAdvertising)
        );
        assert_eq!(
            one(&[0xFA, 0x03, 0x04, 0x06, 0x01]),
            RxEvent::Frame(Inbound::SlowAdvertising)
        );
        assert_eq!(
            one(&[0xFA, 0x03, 0x04, 0x06, 0x09]),
            RxEvent::Frame(Inbound::Link(9))
        );
    }

    #[test]
    fn decode_rssi() {
        assert_eq!(
            one(&[0xFA, 0x03, 0x04, 0x08, 0xF0]),
            RxEvent::Frame(Inbound::Rssi(-16))
        );
    }

    #[test]
    fn decode_dut() {
        assert_eq!(
            one(&[0xFA, 0x04, 0x04, 0x07, 0x01, 0x02]),
            RxEvent::Frame(Inbound::Dut([1, 2]))
        );
    }

    #[test]
    fn decode_passcode() {
        assert_eq!(
            one(&[0xFA, 0x03, 0x04, 0x05, 0x01]),
            RxEvent::Frame(Inbound::Passcode(1))
        );
    }

    #[test]
    fn decode_raw_report() {
        let mut f = [0u8; 35];
        f[..3].copy_from_slice(&[0xFA, 0x21, 0x05]);
        for (i, b) in f[3..].iter_mut().enumerate() {
            *b = i as u8;
        }
        let mut expected = [0u8; 32];
        expected.copy_from_slice(&f[3..]);
        assert_eq!(one(&f), RxEvent::Frame(Inbound::Raw(expected)));
    }

    #[test]
    fn stm32_frame_is_ignored() {
        let mut p = RxParser::new();
        assert!(feed_all(&mut p, &[0xFD, 0x03, 0x04, 0x03, 0x00]).is_empty());
        assert!(p.is_idle());
    }

    #[test]
    fn stray_bytes_before_sync_are_skipped() {
        let mut p = RxParser::new();
        let mut bytes = std::vec![0x00, 0xFD, 0x13];
        bytes.extend_from_slice(&VERSION);
        assert_eq!(
            feed_all(&mut p, &bytes),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn undecoded_type_is_dropped_whole() {
        let mut bytes = std::vec![0xFA, 0x09, 0x01];
        bytes.extend_from_slice(&[0u8; 8]);
        bytes.extend_from_slice(&VERSION);
        let mut p = RxParser::new();
        assert_eq!(
            feed_all(&mut p, &bytes),
            [
                RxEvent::Dropped { ty: 1 },
                RxEvent::Frame(Inbound::Version(*b"0201")),
            ]
        );
    }

    #[test]
    fn invalid_len_resyncs() {
        let mut bytes = std::vec![0xFA, 0xFF];
        bytes.extend_from_slice(&VERSION);
        let mut p = RxParser::new();
        assert_eq!(
            feed_all(&mut p, &bytes),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn zero_len_then_sync_resyncs() {
        let mut bytes = std::vec![0xFA, 0x00];
        bytes.extend_from_slice(&VERSION);
        let mut p = RxParser::new();
        assert_eq!(
            feed_all(&mut p, &bytes),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn sync_in_len_position_restarts_frame() {
        // The first FA is rejected as a len, but it is itself a sync byte.
        let mut bytes = std::vec![0xFA, 0xFA];
        bytes.extend_from_slice(&VERSION);
        let mut p = RxParser::new();
        assert_eq!(
            feed_all(&mut p, &bytes),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn frame_split_across_feeds_decodes() {
        let mut p = RxParser::new();
        assert_eq!(p.feed(VERSION[0]), None);
        assert_eq!(p.feed(VERSION[1]), None);
        assert_eq!(p.feed(VERSION[2]), None);
        assert_eq!(p.feed(VERSION[3]), None);
        assert!(!p.is_idle());
        assert_eq!(
            feed_all(&mut p, &VERSION[4..]),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn reset_discards_partial_frame() {
        let mut p = RxParser::new();
        feed_all(&mut p, &VERSION[..5]);
        p.reset();
        assert!(p.is_idle());
        assert_eq!(
            feed_all(&mut p, &VERSION),
            [RxEvent::Frame(Inbound::Version(*b"0201"))]
        );
    }

    #[test]
    fn gap_mid_frame_discards_partial_frame() {
        let mut p = RxParser::new();
        assert_eq!(p.feed_at(0, VERSION[0]), None);
        assert_eq!(p.feed_at(1_000, VERSION[1]), None);
        assert_eq!(p.feed_at(2_000, VERSION[2]), None);
        // 10 ms of silence: the partial frame is dropped before this byte.
        assert_eq!(p.feed_at(12_000, VERSION[0]), None);
        let mut event = None;
        for (i, &b) in VERSION[1..].iter().enumerate() {
            event = p.feed_at(12_100 + i as u64 * 100, b).or(event);
        }
        assert_eq!(event, Some(RxEvent::Frame(Inbound::Version(*b"0201"))));
    }

    #[test]
    fn short_gap_keeps_partial_frame() {
        let mut p = RxParser::new();
        let mut event = None;
        for (i, &b) in VERSION.iter().enumerate() {
            event = p.feed_at(i as u64 * 4_000, b).or(event);
        }
        assert_eq!(event, Some(RxEvent::Frame(Inbound::Version(*b"0201"))));
    }
    #[test]
    fn answers_match_the_request_only() {
        assert!(Inbound::Version(*b"0201").answers(3, 0));
        assert!(!Inbound::Version(*b"0201").answers(4, 0));
        assert!(Inbound::Address(BtAddr([0; 6])).answers(4, 0));
        assert!(Inbound::PairedSlots(1).answers(6, 5));
        assert!(!Inbound::PairedSlots(1).answers(6, 6));
        for unasked in [
            Inbound::FastAdvertising,
            Inbound::SlowAdvertising,
            Inbound::Connected(2),
            Inbound::Disconnected,
            Inbound::BatteryRequest,
        ] {
            assert!(!unasked.answers(6, 5));
            assert!(!unasked.answers(4, 0));
        }
    }
}
