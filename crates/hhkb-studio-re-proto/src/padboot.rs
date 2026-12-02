//! Host side of the pad bootloader protocol (packet codec and `.cyacd` rows):
//! Cypress `cybtldr` v1 packets as PFU sends them to a CY8C4014 pad, the
//! reply decoder, the Front Left safety gate and the per-row program/verify
//! state machine. Hardware-free: the prober does the I2C transfers and the
//! delays. Protocol, gates and procedure: `docs/pad-flasher.md`; pad-side
//! register behaviour: `docs/touchpad-protocol.md`.

/// Start of packet.
pub const SOP: u8 = 0x01;
/// End of packet.
pub const EOP: u8 = 0x17;
/// Framing bytes around the data: SOP, cmd, len16, checksum16, EOP.
pub const BASE_PACKET_LEN: usize = 7;
/// Largest packet (`MaxTransferSize` of PFU's host).
pub const MAX_PACKET: usize = 64;
/// Bytes of Program Row's data that are not row bytes (array, row16) plus
/// the framing, per the `cybtldr` split rule.
pub const TRANSFER_HEADER: usize = 11;
/// Flash row size.
pub const ROW_SIZE: usize = 64;
/// Row bytes sent by Send Data; the rest ride in Program Row.
pub const SEND_DATA_CHUNK: usize = 53;
/// Row bytes carried by Program Row.
pub const PROGRAM_TAIL: usize = 11;
pub const ARRAY_ID: u8 = 0;
/// First application row; rows below belong to the bootloader.
pub const FIRST_APP_ROW: u16 = 74;
/// Metadata row.
pub const META_ROW: u16 = 255;
pub const SILICON_ID: u32 = 0x0A48_119A;
pub const SILICON_REV: u8 = 0x00;
pub const BL_VERSION_BYTE2: u8 = 0x01;
/// The only pad this module ever addresses.
pub const FRONT_LEFT_ADDR: u8 = 0x09;
/// Pad id (register `0x06`) of Front Left's own image.
pub const FRONT_LEFT_PAD_ID: u8 = 0x22;
/// Register holding the pad id.
pub const REG_PAD_ID: u8 = 0x06;
/// Offset 0, registers 0..3 at stock defaults, register 4 = `0xAA`.
pub const ENTRY_WRITE: [u8; 6] = [0x00, 0x00, 0x40, 0x00, 0x02, 0xAA];
pub const WRITE_SETTLE_MS: u64 = 16;
pub const READ_SETTLE_MS: u64 = 1;
/// PFU waits 130 ms with pads forced awake; a pad here may be asleep.
pub const ENTRY_WAIT_MS: u64 = 1000;
pub const ADDR_NACK_RETRIES: u32 = 5;
pub const ADDR_NACK_RETRY_MS: u64 = 10;
/// Per clock; a pad never NACKs deliberately, it stretches.
pub const STRETCH_LIMIT_MS: u64 = 1000;
pub const PIN_ESCAPE_HOLD_MS: u64 = 5000;

/// Bootloader commands this module builds. Erase Row (0x34), Sync (0x35) and
/// Set Active App (0x36) are deliberately absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Cmd {
    VerifyChecksum = 0x31,
    GetFlashSize = 0x32,
    SendData = 0x37,
    Enter = 0x38,
    ProgramRow = 0x39,
    VerifyRow = 0x3A,
    Exit = 0x3B,
    GetMetadata = 0x3C,
}

impl Cmd {
    /// Bytes to read for the reply (7 + data); 0 for Exit, which has none.
    pub const fn reply_len(self) -> usize {
        match self {
            Cmd::VerifyChecksum | Cmd::VerifyRow => 8,
            Cmd::GetFlashSize => 11,
            Cmd::SendData | Cmd::ProgramRow => 7,
            Cmd::Enter => 15,
            Cmd::Exit => 0,
            Cmd::GetMetadata => 63,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Cmd::VerifyChecksum => "csum",
            Cmd::GetFlashSize => "size",
            Cmd::SendData => "send",
            Cmd::Enter => "enter",
            Cmd::ProgramRow => "prog",
            Cmd::VerifyRow => "verify",
            Cmd::Exit => "exit",
            Cmd::GetMetadata => "meta",
        }
    }
}

/// Name of a bootloader status code.
pub fn status_name(code: u8) -> &'static str {
    match code {
        0x00 => "success",
        0x01 => "key",
        0x02 => "verify",
        0x03 => "length",
        0x04 => "data",
        0x05 => "command",
        0x06 => "device",
        0x07 => "version",
        0x08 => "checksum",
        0x09 => "array",
        0x0A => "row",
        0x0B => "protect",
        0x0C => "app",
        0x0D => "active",
        0x0E => "callback",
        0x0F => "unknown",
        _ => "other",
    }
}

/// Basic-summation packet checksum: two's complement of the 16-bit byte sum.
pub fn checksum16(bytes: &[u8]) -> u16 {
    let sum = bytes
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    (!sum).wrapping_add(1)
}

/// Verify Row's checksum: two's complement of the 8-bit byte sum.
pub fn row_checksum8(data: &[u8]) -> u8 {
    0u8.wrapping_sub(data.iter().fold(0u8, |acc, &b| acc.wrapping_add(b)))
}

/// One encoded host packet, at most [`MAX_PACKET`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    buf: [u8; MAX_PACKET],
    len: usize,
}

impl Packet {
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// Frame `cmd` and `data`; `None` if the packet would exceed [`MAX_PACKET`].
pub fn encode(cmd: Cmd, data: &[u8]) -> Option<Packet> {
    if data.len() > MAX_PACKET - BASE_PACKET_LEN {
        return None;
    }
    let mut buf = [0u8; MAX_PACKET];
    let n = data.len();
    buf[0] = SOP;
    buf[1] = cmd as u8;
    buf[2..4].copy_from_slice(&(n as u16).to_le_bytes());
    buf[4..4 + n].copy_from_slice(data);
    let ck = checksum16(&buf[..4 + n]);
    buf[4 + n..6 + n].copy_from_slice(&ck.to_le_bytes());
    buf[6 + n] = EOP;
    Some(Packet {
        buf,
        len: BASE_PACKET_LEN + n,
    })
}

fn fixed(cmd: Cmd, data: &[u8]) -> Packet {
    encode(cmd, data).expect("short packet")
}

pub fn enter() -> Packet {
    fixed(Cmd::Enter, &[])
}

/// Exactly PFU's 8 bytes (array id 0 as data).
pub fn exit() -> Packet {
    fixed(Cmd::Exit, &[0x00])
}

pub fn get_flash_size() -> Packet {
    fixed(Cmd::GetFlashSize, &[0x00])
}

pub fn verify_checksum() -> Packet {
    fixed(Cmd::VerifyChecksum, &[])
}

pub fn get_metadata() -> Packet {
    fixed(Cmd::GetMetadata, &[0x00])
}

pub fn verify_row(row: u16) -> Packet {
    let r = row.to_le_bytes();
    fixed(Cmd::VerifyRow, &[ARRAY_ID, r[0], r[1]])
}

/// Send Data with up to 57 bytes.
pub fn send_data(chunk: &[u8]) -> Option<Packet> {
    encode(Cmd::SendData, chunk)
}

/// Program Row: array, row (LE), then the last row bytes (`tail`).
pub fn program_row(row: u16, tail: &[u8]) -> Option<Packet> {
    let mut data = [0u8; MAX_PACKET - BASE_PACKET_LEN];
    if tail.len() > data.len() - 3 {
        return None;
    }
    let r = row.to_le_bytes();
    data[..3].copy_from_slice(&[ARRAY_ID, r[0], r[1]]);
    data[3..3 + tail.len()].copy_from_slice(tail);
    encode(Cmd::ProgramRow, &data[..3 + tail.len()])
}

/// Why a reply was not usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyError {
    /// Every byte read `0xFF`: nothing drove the bus.
    NoResponse,
    /// Short, bad SOP, bad EOP or inconsistent length field.
    Framing,
    Checksum,
}

impl ReplyError {
    pub const fn name(self) -> &'static str {
        match self {
            ReplyError::NoResponse => "noreply",
            ReplyError::Framing => "framing",
            ReplyError::Checksum => "checksum",
        }
    }
}

/// A framed, checksum-correct reply.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply<'a> {
    pub status: u8,
    pub data: &'a [u8],
}

/// Validate a reply read from the pad. Success needs `data_len` data bytes;
/// an error status may carry none. Bytes after the packet are ignored.
pub fn decode(buf: &[u8], data_len: usize) -> Result<Reply<'_>, ReplyError> {
    if !buf.is_empty() && buf.iter().all(|&b| b == 0xFF) {
        return Err(ReplyError::NoResponse);
    }
    if buf.len() < BASE_PACKET_LEN || buf[0] != SOP {
        return Err(ReplyError::Framing);
    }
    let status = buf[1];
    let n = usize::from(u16::from_le_bytes([buf[2], buf[3]]));
    let len_ok = match status {
        0 => n == data_len,
        _ => n == 0 || n == data_len,
    };
    if !len_ok || BASE_PACKET_LEN + n > buf.len() || buf[6 + n] != EOP {
        return Err(ReplyError::Framing);
    }
    let want = u16::from_le_bytes([buf[4 + n], buf[5 + n]]);
    if checksum16(&buf[..4 + n]) != want {
        return Err(ReplyError::Checksum);
    }
    Ok(Reply {
        status,
        data: &buf[4..4 + n],
    })
}

/// Data of an Enter reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnterInfo {
    pub silicon_id: u32,
    pub silicon_rev: u8,
    pub bl_version: [u8; 3],
}

impl EnterInfo {
    /// `data` is the 8 data bytes: id (LE u32), revision, version.
    pub fn parse(data: &[u8]) -> Option<EnterInfo> {
        if data.len() != 8 {
            return None;
        }
        Some(EnterInfo {
            silicon_id: u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
            silicon_rev: data[4],
            bl_version: [data[5], data[6], data[7]],
        })
    }

    /// PFU's own acceptance test.
    pub fn matches(&self) -> bool {
        self.silicon_id == SILICON_ID
            && self.silicon_rev == SILICON_REV
            && self.bl_version[2] == BL_VERSION_BYTE2
    }
}

/// Why the gate refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotFrontLeft,
    NotFrontLeftImage,
    NotEntered,
    RowOutOfRange,
    WrongSilicon,
    Forbidden,
}

impl Refusal {
    /// Console text.
    pub const fn message(self) -> &'static str {
        match self {
            Refusal::NotFrontLeft => "addr must be 09 (Front Left only)",
            Refusal::NotFrontLeftImage => "pad id is not 0x22 (Front Left)",
            Refusal::NotEntered => "not in bootloader session (AT+PADBLENTER first)",
            Refusal::RowOutOfRange => "row must be 4a..ff",
            Refusal::WrongSilicon => "wrong silicon id",
            Refusal::Forbidden => "command not allowed",
        }
    }
}

/// Session gate. Only ever about [`FRONT_LEFT_ADDR`]: nothing is allowed
/// for another address, and nothing but Enter before a valid Enter reply.
/// Two exceptions, both after a well-framed bootloader reply from the address:
/// Exit is allowed, so a pad whose Enter is refused is not left stranded; and
/// when that reply was an error status to a resumed Enter (the stock
/// bootloader has refused every Enter after the first), Get Flash Size is
/// allowed and a reply with the Front Left row range confirms the session.
/// That confirmation rests on the address and the flash layout, not on the
/// silicon id.
#[derive(Debug, Default)]
pub struct Gate {
    entry_written: bool,
    confirmed: bool,
    answering: bool,
    resumable: bool,
}

impl Gate {
    pub const fn new() -> Self {
        Gate {
            entry_written: false,
            confirmed: false,
            answering: false,
            resumable: false,
        }
    }

    /// The `0xAA` entry write needs the fixed address and a pad whose own
    /// image (register `0x06`) says Front Left.
    pub fn allow_entry(&self, addr: u8, pad_id_reg: u8) -> Result<(), Refusal> {
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft);
        }
        if pad_id_reg != FRONT_LEFT_PAD_ID {
            return Err(Refusal::NotFrontLeftImage);
        }
        Ok(())
    }

    /// The entry write was sent; any earlier confirmation is void.
    pub fn entry_written(&mut self) {
        self.entry_written = true;
        self.confirmed = false;
        self.answering = false;
        self.resumable = false;
    }

    /// Enter drew a well-framed reply that did not confirm the session: a
    /// bootloader is answering at the address (the stock application cannot
    /// frame one). An earlier confirmation stands and Exit opens. `refused`
    /// is true when the reply was an error status, which also opens Get
    /// Flash Size; a reply with the wrong identity opens Exit only.
    pub fn bootloader_answered(&mut self, refused: bool) {
        self.answering = true;
        self.resumable = refused;
    }

    /// Judge a Get Flash Size reply during a resume: the Front Left row
    /// range confirms the session.
    pub fn flash_size_reply(&mut self, first: u16, last: u16) {
        if self.resumable && first == FIRST_APP_ROW && last == META_ROW {
            self.confirmed = true;
        }
    }

    /// Enter follows an entry write, or `resume` (pad already in bootloader).
    pub fn allow_enter(&self, addr: u8, resume: bool) -> Result<(), Refusal> {
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft);
        }
        if !(self.entry_written || resume) {
            return Err(Refusal::NotEntered);
        }
        Ok(())
    }

    /// Judge the Enter reply; only a matching silicon opens the gate.
    pub fn enter_reply(&mut self, info: &EnterInfo) -> Result<(), Refusal> {
        self.confirmed = info.matches();
        if self.confirmed {
            Ok(())
        } else {
            Err(Refusal::WrongSilicon)
        }
    }

    /// Any bootloader packet other than Enter. `row` is the target row for
    /// Send Data, Program Row and Verify Row.
    pub fn allow(&self, addr: u8, cmd: Cmd, row: Option<u16>) -> Result<(), Refusal> {
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft);
        }
        if cmd == Cmd::Exit && self.answering {
            return Ok(());
        }
        if cmd == Cmd::GetFlashSize && self.resumable {
            return Ok(());
        }
        if !self.confirmed {
            return Err(Refusal::NotEntered);
        }
        match cmd {
            Cmd::Enter => Err(Refusal::Forbidden),
            Cmd::SendData | Cmd::ProgramRow => match row {
                Some(r) if (FIRST_APP_ROW..=META_ROW).contains(&r) => Ok(()),
                _ => Err(Refusal::RowOutOfRange),
            },
            Cmd::VerifyRow => match row {
                Some(r) if r <= META_ROW => Ok(()),
                _ => Err(Refusal::RowOutOfRange),
            },
            Cmd::VerifyChecksum | Cmd::GetFlashSize | Cmd::Exit | Cmd::GetMetadata => Ok(()),
        }
    }

    /// Exit was attempted (successfully or not): the session is over.
    pub fn exited(&mut self) {
        self.entry_written = false;
        self.confirmed = false;
        self.answering = false;
        self.resumable = false;
    }

    pub fn confirmed(&self) -> bool {
        self.confirmed
    }
}

/// Packet exchange a row goes through, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    SendData,
    ProgramRow,
    VerifyRow,
}

impl Phase {
    pub const fn name(self) -> &'static str {
        match self {
            Phase::SendData => "send",
            Phase::ProgramRow => "prog",
            Phase::VerifyRow => "verify",
        }
    }
}

/// One bus transfer for the caller to perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Xfer {
    Write(Packet),
    /// Write `[0x00]`, repeated START, read this many bytes.
    Read(usize),
}

/// What the caller reports back.
#[derive(Debug)]
pub enum XferResult<'a> {
    Wrote,
    Read(&'a [u8]),
    /// No ack after retries, data NACK, or SCL stuck.
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowOutcome {
    Ok { cks: u8 },
    Lost { phase: Phase },
    BadReply { phase: Phase, err: ReplyError },
    Status { phase: Phase, code: u8 },
    Mismatch { got: u8, want: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Next(Xfer),
    Done(RowOutcome),
}

/// Programs and verifies one row: Send Data (53 bytes), Program Row (array,
/// row, 11 bytes), Verify Row. Never re-sends a packet; any anomaly ends it.
pub struct RowFlash {
    row: u16,
    data: [u8; ROW_SIZE],
    phase: Phase,
    awaiting_read: bool,
}

impl RowFlash {
    pub fn new(row: u16, data: &[u8; ROW_SIZE]) -> Result<Self, Refusal> {
        if !(FIRST_APP_ROW..=META_ROW).contains(&row) {
            return Err(Refusal::RowOutOfRange);
        }
        Ok(RowFlash {
            row,
            data: *data,
            phase: Phase::SendData,
            awaiting_read: false,
        })
    }

    /// First transfer: Send Data.
    pub fn start(&mut self) -> Xfer {
        self.phase = Phase::SendData;
        self.awaiting_read = false;
        Xfer::Write(send_data(&self.data[..SEND_DATA_CHUNK]).expect("chunk fits"))
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn advance(&mut self, r: XferResult<'_>) -> Step {
        let phase = self.phase;
        match r {
            XferResult::Lost => Step::Done(RowOutcome::Lost { phase }),
            XferResult::Wrote if !self.awaiting_read => {
                self.awaiting_read = true;
                Step::Next(Xfer::Read(match phase {
                    Phase::VerifyRow => Cmd::VerifyRow.reply_len(),
                    Phase::SendData => Cmd::SendData.reply_len(),
                    Phase::ProgramRow => Cmd::ProgramRow.reply_len(),
                }))
            }
            // Out-of-sequence result: the caller broke the protocol.
            XferResult::Wrote => Step::Done(RowOutcome::Lost { phase }),
            XferResult::Read(_) if !self.awaiting_read => {
                Step::Done(RowOutcome::Lost { phase })
            }
            XferResult::Read(buf) => {
                let data_len = usize::from(phase == Phase::VerifyRow);
                let reply = match decode(buf, data_len) {
                    Ok(r) => r,
                    Err(err) => return Step::Done(RowOutcome::BadReply { phase, err }),
                };
                if reply.status != 0 {
                    return Step::Done(RowOutcome::Status {
                        phase,
                        code: reply.status,
                    });
                }
                self.awaiting_read = false;
                match phase {
                    Phase::SendData => {
                        self.phase = Phase::ProgramRow;
                        let p = program_row(self.row, &self.data[SEND_DATA_CHUNK..])
                            .expect("tail fits");
                        Step::Next(Xfer::Write(p))
                    }
                    Phase::ProgramRow => {
                        self.phase = Phase::VerifyRow;
                        Step::Next(Xfer::Write(verify_row(self.row)))
                    }
                    Phase::VerifyRow => {
                        let got = reply.data[0];
                        let want = row_checksum8(&self.data);
                        Step::Done(match got == want {
                            true => RowOutcome::Ok { cks: got },
                            false => RowOutcome::Mismatch { got, want },
                        })
                    }
                }
            }
        }
    }
}

/// Failure to read a `.cyacd` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CyacdError {
    Header,
    NotRow,
    Hex,
    Size,
    Checksum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CyacdHeader {
    /// Big-endian in the file.
    pub silicon_id: u32,
    pub silicon_rev: u8,
    pub checksum_type: u8,
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(s: &[u8], i: usize) -> Result<u8, CyacdError> {
    let hi = hex_val(s[2 * i]).ok_or(CyacdError::Hex)?;
    let lo = hex_val(s[2 * i + 1]).ok_or(CyacdError::Hex)?;
    Ok(hi << 4 | lo)
}

/// First line of a `.cyacd`: id (4), revision (1), checksum type (1).
pub fn parse_cyacd_header(line: &str) -> Result<CyacdHeader, CyacdError> {
    let s = line.trim().as_bytes();
    if s.len() != 12 {
        return Err(CyacdError::Header);
    }
    let mut b = [0u8; 6];
    for (i, v) in b.iter_mut().enumerate() {
        *v = hex_byte(s, i)?;
    }
    Ok(CyacdHeader {
        silicon_id: u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        silicon_rev: b[4],
        checksum_type: b[5],
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CyacdRow {
    pub array_id: u8,
    pub row: u16,
    pub data: [u8; ROW_SIZE],
    pub checksum: u8,
}

impl CyacdRow {
    /// What Verify Row must return for this row.
    pub fn verify_cks(&self) -> u8 {
        row_checksum8(&self.data)
    }
}

/// One data line: `:` array, row (BE), size (BE), data, checksum.
pub fn parse_cyacd_row(line: &str) -> Result<CyacdRow, CyacdError> {
    let rest = line
        .trim()
        .strip_prefix(':')
        .ok_or(CyacdError::NotRow)?
        .as_bytes();
    if rest.len() % 2 != 0 {
        return Err(CyacdError::Hex);
    }
    let n = rest.len() / 2;
    const FULL: usize = 5 + ROW_SIZE + 1;
    if n < 5 {
        return Err(CyacdError::Size);
    }
    let size = u16::from_be_bytes([hex_byte(rest, 3)?, hex_byte(rest, 4)?]);
    if usize::from(size) != ROW_SIZE || n != FULL {
        return Err(CyacdError::Size);
    }
    let mut sum = 0u8;
    let mut data = [0u8; ROW_SIZE];
    for i in 0..FULL - 1 {
        let b = hex_byte(rest, i)?;
        sum = sum.wrapping_add(b);
        if i >= 5 {
            data[i - 5] = b;
        }
    }
    let checksum = hex_byte(rest, FULL - 1)?;
    if 0u8.wrapping_sub(sum) != checksum {
        return Err(CyacdError::Checksum);
    }
    Ok(CyacdRow {
        array_id: hex_byte(rest, 0)?,
        row: u16::from_be_bytes([hex_byte(rest, 1)?, hex_byte(rest, 2)?]),
        data,
        checksum,
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// A stock pad image from `out/`. PFU's files are not in the repository;
    /// `nu toolkit/mod.nu fw unpack <container>` produces them.
    fn stock_image(name: &str) -> Option<std::string::String> {
        let path = std::format!("{}/../../out/{}", env!("CARGO_MANIFEST_DIR"), name);
        std::fs::read_to_string(path).ok()
    }

    /// Binds a stock image as `&str`, or ends the test when the file is absent.
    macro_rules! stock_or_skip {
        ($var:ident, $name:literal) => {
            let Some(image) = stock_image($name) else {
                std::eprintln!("skipped: out/{} is missing, run `fw unpack`", $name);
                return;
            };
            #[allow(non_snake_case)]
            let $var: &str = &image;
        };
    }

    fn hexs(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    fn rows(text: &str) -> Vec<CyacdRow> {
        text.lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty())
            .map(|l| parse_cyacd_row(l).unwrap())
            .collect()
    }

    #[test]
    fn simple_vectors() {
        assert_eq!(enter().as_bytes(), hexs("01 38 00 00 C7 FF 17"));
        assert_eq!(exit().as_bytes(), hexs("01 3B 01 00 00 C3 FF 17"));
        assert_eq!(get_flash_size().as_bytes(), hexs("01 32 01 00 00 CC FF 17"));
        assert_eq!(verify_checksum().as_bytes(), hexs("01 31 00 00 CE FF 17"));
        assert_eq!(get_metadata().as_bytes(), hexs("01 3C 01 00 00 C2 FF 17"));
        assert_eq!(verify_row(74).as_bytes(), hexs("01 3A 03 00 00 4A 00 78 FF 17"));
        assert_eq!(verify_row(255).as_bytes(), hexs("01 3A 03 00 00 FF 00 C3 FE 17"));
    }

    #[test]
    fn row_packets_and_split() {
        stock_or_skip!(TP2, "tp2.cyacd");
        let r = &rows(TP2)[0];
        assert_eq!(r.row, 74);
        let s = send_data(&r.data[..SEND_DATA_CHUNK]).unwrap();
        assert_eq!(s.as_bytes().len(), 60);
        assert_eq!(&s.as_bytes()[s.as_bytes().len() - 3..], &hexs("E2 F2 17")[..]);
        let p = program_row(74, &r.data[SEND_DATA_CHUNK..]).unwrap();
        assert_eq!(p.as_bytes().len(), 21);
        assert_eq!(
            p.as_bytes(),
            hexs("01 39 0E 00 00 4A 00 48 07 21 01 60 FF 21 25 31 81 60 46 FC 17")
        );
        assert_eq!(SEND_DATA_CHUNK + PROGRAM_TAIL, ROW_SIZE);
        assert!(send_data(&[0; 58]).is_none());
        assert!(program_row(74, &[0; 55]).is_none());
        assert!(encode(Cmd::SendData, &[0; 58]).is_none());
    }

    #[test]
    fn meta_rows_of_tp2() {
        stock_or_skip!(TP2, "tp2.cyacd");
        let all = rows(TP2);
        let by = |n: u16| all.iter().find(|r| r.row == n).unwrap();
        let p = program_row(251, &by(251).data[SEND_DATA_CHUNK..]).unwrap();
        let want = hexs("01 39 0E 00 00 FB 00 00 00 00 00 00 00 00 00 00 00 00 BD FE 17");
        assert_eq!(p.as_bytes(), want);
        let p = program_row(255, &by(255).data[SEND_DATA_CHUNK..]).unwrap();
        let want = hexs("01 39 0E 00 00 FF 00 00 00 00 00 00 00 00 00 00 00 00 B9 FE 17");
        assert_eq!(p.as_bytes(), want);
        assert_eq!(by(251).verify_cks(), 0x27);
        assert_eq!(by(255).verify_cks(), 0x86);
        assert_eq!(by(74).verify_cks(), 0x27);
    }

    #[test]
    fn reply_lengths_and_names() {
        assert_eq!(Cmd::Enter.reply_len(), 15);
        assert_eq!(Cmd::GetFlashSize.reply_len(), 11);
        assert_eq!(Cmd::SendData.reply_len(), 7);
        assert_eq!(Cmd::ProgramRow.reply_len(), 7);
        assert_eq!(Cmd::VerifyRow.reply_len(), 8);
        assert_eq!(Cmd::VerifyChecksum.reply_len(), 8);
        assert_eq!(Cmd::GetMetadata.reply_len(), 63);
        assert_eq!(Cmd::Exit.reply_len(), 0);
        assert_eq!(Cmd::GetMetadata.name(), "meta");
        assert_eq!(status_name(0x0A), "row");
        assert_eq!(status_name(0x40), "other");
        assert_eq!(ReplyError::NoResponse.name(), "noreply");
    }

    fn reply_bytes(status: u8, data: &[u8]) -> Vec<u8> {
        let mut v = std::vec![SOP, status];
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        let ck = checksum16(&v);
        v.extend_from_slice(&ck.to_le_bytes());
        v.push(EOP);
        v
    }

    #[test]
    fn decode_cases() {
        let ok = reply_bytes(0, &[1, 2]);
        assert_eq!(decode(&ok, 2), Ok(Reply { status: 0, data: &[1, 2] }));
        assert_eq!(decode(&hexs("01 0A 00 00 F5 FF 17"), 0).unwrap().status, 0x0A);
        assert_eq!(reply_bytes(0x0A, &[]), hexs("01 0A 00 00 F5 FF 17"));
        // Error status with data_len expected and no data is fine.
        assert_eq!(decode(&hexs("01 0A 00 00 F5 FF 17"), 8).unwrap().data.len(), 0);
        assert_eq!(decode(&[0xFF; 15], 8), Err(ReplyError::NoResponse));
        let mut bad = ok.clone();
        bad[0] = 0x02;
        assert_eq!(decode(&bad, 2), Err(ReplyError::Framing));
        let mut bad = ok.clone();
        *bad.last_mut().unwrap() = 0x18;
        assert_eq!(decode(&bad, 2), Err(ReplyError::Framing));
        assert_eq!(decode(&ok, 3), Err(ReplyError::Framing));
        assert_eq!(decode(&ok[..6], 2), Err(ReplyError::Framing));
        assert_eq!(decode(&[], 0), Err(ReplyError::Framing));
        // Length field larger than the buffer.
        assert_eq!(decode(&ok[..8], 2), Err(ReplyError::Framing));
        let mut bad = ok.clone();
        bad[4] ^= 1;
        assert_eq!(decode(&bad, 2), Err(ReplyError::Checksum));
        let mut long = ok.clone();
        long.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
        assert_eq!(decode(&long, 2).unwrap().data, &[1, 2]);
    }

    #[test]
    fn enter_info() {
        let d = [0x9A, 0x11, 0x48, 0x0A, 0x00, 0x01, 0x02, 0x01];
        let i = EnterInfo::parse(&d).unwrap();
        assert_eq!(i.silicon_id, SILICON_ID);
        assert!(i.matches());
        assert!(EnterInfo::parse(&d[..7]).is_none());
        for (idx, v) in [(0, 0x9B), (4, 0x01), (7, 0x02)] {
            let mut e = d;
            e[idx] = v;
            assert!(!EnterInfo::parse(&e).unwrap().matches());
        }
        // Bytes 5 and 6 of the version are not checked.
        let mut e = d;
        e[5] = 9;
        assert!(EnterInfo::parse(&e).unwrap().matches());
    }

    #[test]
    fn cyacd_tp2() {
        stock_or_skip!(TP2, "tp2.cyacd");
        let h = parse_cyacd_header(TP2.lines().next().unwrap()).unwrap();
        assert_eq!(h.silicon_id, SILICON_ID);
        assert_eq!((h.silicon_rev, h.checksum_type), (0, 0));
        let all = rows(TP2);
        assert_eq!(all.len(), 179);
        assert_eq!(all[0].row, 74);
        assert_eq!(all[177].row, 251);
        assert_eq!(all.last().unwrap().row, 255);
        for r in &all {
            let want = r
                .checksum
                .wrapping_add(r.array_id)
                .wrapping_add(r.row as u8)
                .wrapping_add((r.row >> 8) as u8)
                .wrapping_add(ROW_SIZE as u8);
            assert_eq!(r.verify_cks(), want, "row {}", r.row);
        }
    }

    #[test]
    fn cyacd_rejections() {
        stock_or_skip!(TP2, "tp2.cyacd");
        assert_eq!(parse_cyacd_header("0A48119A00"), Err(CyacdError::Header));
        assert_eq!(parse_cyacd_header("0A48119A000000"), Err(CyacdError::Header));
        assert_eq!(parse_cyacd_header("0A48119A00ZZ"), Err(CyacdError::Hex));
        let line = TP2.lines().nth(1).unwrap();
        let n = line.len();
        let mut bad = std::string::String::from(&line[..n - 2]);
        bad.push_str(if line.ends_with("00") { "01" } else { "00" });
        assert_eq!(parse_cyacd_row(&bad), Err(CyacdError::Checksum));
        let size = line.replacen(":00004A0040", ":00004A0041", 1);
        assert_eq!(parse_cyacd_row(&size), Err(CyacdError::Size));
        assert_eq!(parse_cyacd_row(&line[..n - 2]), Err(CyacdError::Size));
        assert_eq!(parse_cyacd_row(&line[1..]), Err(CyacdError::NotRow));
        assert_eq!(parse_cyacd_row(":0000"), Err(CyacdError::Size));
        let g = line.replacen(":00004A0040", ":00004A004G", 1);
        assert_eq!(parse_cyacd_row(&g), Err(CyacdError::Hex));
    }

    #[test]
    fn gate_entry_and_session() {
        let mut g = Gate::new();
        for a in [0x08, 0x0A, 0x0B] {
            assert_eq!(g.allow_entry(a, 0x22), Err(Refusal::NotFrontLeft));
            assert_eq!(g.allow_enter(a, true), Err(Refusal::NotFrontLeft));
            assert_eq!(g.allow(a, Cmd::GetMetadata, None), Err(Refusal::NotFrontLeft));
        }
        assert_eq!(g.allow_entry(0x09, 0x12), Err(Refusal::NotFrontLeftImage));
        assert_eq!(g.allow_entry(0x09, 0x22), Ok(()));
        // Nothing but Enter before an Enter reply.
        for c in [Cmd::GetFlashSize, Cmd::Exit, Cmd::GetMetadata, Cmd::VerifyChecksum] {
            assert_eq!(g.allow(0x09, c, None), Err(Refusal::NotEntered));
        }
        assert_eq!(g.allow(0x09, Cmd::SendData, Some(80)), Err(Refusal::NotEntered));
        assert_eq!(g.allow_enter(0x09, false), Err(Refusal::NotEntered));
        g.entry_written();
        assert_eq!(g.allow_enter(0x09, false), Ok(()));
        let bad = EnterInfo { silicon_id: 1, silicon_rev: 0, bl_version: [0, 0, 1] };
        assert_eq!(g.enter_reply(&bad), Err(Refusal::WrongSilicon));
        assert!(!g.confirmed());
        assert_eq!(g.allow(0x09, Cmd::GetMetadata, None), Err(Refusal::NotEntered));
        let good = EnterInfo { silicon_id: SILICON_ID, silicon_rev: 0, bl_version: [1, 2, 1] };
        assert_eq!(g.enter_reply(&good), Ok(()));
        assert!(g.confirmed());
        assert_eq!(g.allow(0x09, Cmd::GetMetadata, None), Ok(()));
        assert_eq!(g.allow(0x09, Cmd::Exit, None), Ok(()));
        assert_eq!(g.allow(0x09, Cmd::Enter, None), Err(Refusal::Forbidden));
        for c in [Cmd::SendData, Cmd::ProgramRow] {
            assert_eq!(g.allow(0x09, c, Some(0)), Err(Refusal::RowOutOfRange));
            assert_eq!(g.allow(0x09, c, Some(73)), Err(Refusal::RowOutOfRange));
            assert_eq!(g.allow(0x09, c, Some(256)), Err(Refusal::RowOutOfRange));
            assert_eq!(g.allow(0x09, c, None), Err(Refusal::RowOutOfRange));
            assert_eq!(g.allow(0x09, c, Some(74)), Ok(()));
            assert_eq!(g.allow(0x09, c, Some(255)), Ok(()));
        }
        assert_eq!(g.allow(0x09, Cmd::VerifyRow, Some(0)), Ok(()));
        assert_eq!(g.allow(0x09, Cmd::VerifyRow, Some(256)), Err(Refusal::RowOutOfRange));
        // A new entry write voids the confirmation.
        g.entry_written();
        assert!(!g.confirmed());
        assert_eq!(g.enter_reply(&good), Ok(()));
        g.exited();
        assert!(!g.confirmed());
        assert_eq!(g.allow(0x09, Cmd::GetMetadata, None), Err(Refusal::NotEntered));
        assert_eq!(g.allow_enter(0x09, false), Err(Refusal::NotEntered));
    }

    #[test]
    fn gate_resume() {
        let mut g = Gate::new();
        assert_eq!(g.allow_enter(0x09, true), Ok(()));
        let good = EnterInfo { silicon_id: SILICON_ID, silicon_rev: 0, bl_version: [0, 0, 1] };
        g.enter_reply(&good).unwrap();
        assert_eq!(g.allow(0x09, Cmd::GetFlashSize, None), Ok(()));
        // An Enter refused with an error status keeps the session.
        g.bootloader_answered(true);
        assert_eq!(g.allow(0x09, Cmd::GetFlashSize, None), Ok(()));
    }

    #[test]
    fn gate_exit_only_after_refused_enter() {
        // Wrong identity: Exit only, and no way to confirm.
        let mut g = Gate::new();
        g.bootloader_answered(false);
        assert!(!g.confirmed());
        assert_eq!(g.allow(0x09, Cmd::Exit, None), Ok(()));
        assert_eq!(g.allow(0x0A, Cmd::Exit, None), Err(Refusal::NotFrontLeft));
        for c in [Cmd::GetFlashSize, Cmd::GetMetadata, Cmd::VerifyChecksum] {
            assert_eq!(g.allow(0x09, c, None), Err(Refusal::NotEntered));
        }
        assert_eq!(g.allow(0x09, Cmd::ProgramRow, Some(80)), Err(Refusal::NotEntered));
        g.flash_size_reply(74, 255);
        assert!(!g.confirmed());
        g.exited();
        assert_eq!(g.allow(0x09, Cmd::Exit, None), Err(Refusal::NotEntered));
    }

    #[test]
    fn gate_resume_confirmed_by_flash_size() {
        let mut g = Gate::new();
        g.bootloader_answered(true);
        assert_eq!(g.allow(0x09, Cmd::Exit, None), Ok(()));
        assert_eq!(g.allow(0x09, Cmd::GetFlashSize, None), Ok(()));
        assert_eq!(g.allow(0x09, Cmd::ProgramRow, Some(80)), Err(Refusal::NotEntered));
        // Another device's layout does not confirm.
        g.flash_size_reply(0x40, 0xFF);
        assert!(!g.confirmed());
        g.flash_size_reply(74, 255);
        assert!(g.confirmed());
        assert_eq!(g.allow(0x09, Cmd::ProgramRow, Some(80)), Ok(()));
        g.exited();
        assert_eq!(g.allow(0x09, Cmd::GetFlashSize, None), Err(Refusal::NotEntered));
    }

    /// Minimal model of the pad bootloader's row handling.
    struct Sim {
        flash: Vec<[u8; 64]>,
        buf: Vec<u8>,
        reply: Vec<u8>,
        min_row: u16,
        flip_on_prog: bool,
    }

    impl Sim {
        fn new(from: &[CyacdRow]) -> Sim {
            let mut flash = std::vec![[0u8; 64]; 256];
            for r in from {
                flash[r.row as usize] = r.data;
            }
            Sim { flash, buf: Vec::new(), reply: Vec::new(), min_row: 74, flip_on_prog: false }
        }

        fn handle(&mut self, p: &[u8]) {
            let n = usize::from(u16::from_le_bytes([p[2], p[3]]));
            let framed = p[0] == SOP
                && p.len() == 7 + n
                && p[6 + n] == EOP
                && checksum16(&p[..4 + n]) == u16::from_le_bytes([p[4 + n], p[5 + n]]);
            if !framed {
                self.reply = reply_bytes(0x08, &[]);
                return;
            }
            let data = &p[4..4 + n];
            self.reply = match p[1] {
                0x37 => {
                    self.buf.extend_from_slice(data);
                    reply_bytes(0, &[])
                }
                0x39 => {
                    let row = u16::from_le_bytes([data[1], data[2]]);
                    self.buf.extend_from_slice(&data[3..]);
                    let tail_ok = self.buf.len() == 64;
                    let buf = std::mem::take(&mut self.buf);
                    match (row < self.min_row, tail_ok) {
                        (true, _) => reply_bytes(0x0A, &[]),
                        (_, false) => reply_bytes(0x03, &[]),
                        _ => {
                            self.flash[row as usize].copy_from_slice(&buf);
                            if self.flip_on_prog {
                                self.flash[row as usize][10] ^= 0x01;
                            }
                            reply_bytes(0, &[])
                        }
                    }
                }
                0x3A => {
                    let row = u16::from_le_bytes([data[1], data[2]]);
                    reply_bytes(0, &[row_checksum8(&self.flash[row as usize])])
                }
                _ => reply_bytes(0x05, &[]),
            };
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        LostWrite(Phase),
        LostRead(Phase),
        Corrupt,
        Blank,
    }

    /// Run one row to completion; returns the outcome and the number of
    /// writes per phase.
    fn drive(sim: &mut Sim, row: &CyacdRow, fault: Fault) -> (RowOutcome, [u32; 3]) {
        let mut rf = RowFlash::new(row.row, &row.data).unwrap();
        let mut writes = [0u32; 3];
        let mut xfer = rf.start();
        loop {
            let phase = rf.phase();
            let step = match xfer {
                Xfer::Write(p) => {
                    writes[phase as usize] += 1;
                    match fault == Fault::LostWrite(phase) {
                        true => rf.advance(XferResult::Lost),
                        false => {
                            sim.handle(p.as_bytes());
                            rf.advance(XferResult::Wrote)
                        }
                    }
                }
                Xfer::Read(n) => {
                    let mut got = sim.reply.clone();
                    got.resize(n, 0xFF);
                    match fault {
                        Fault::LostRead(ph) if ph == phase => rf.advance(XferResult::Lost),
                        Fault::Corrupt if phase == Phase::ProgramRow => {
                            got[4] ^= 0x10;
                            rf.advance(XferResult::Read(&got))
                        }
                        Fault::Blank if phase == Phase::SendData => {
                            got.fill(0xFF);
                            rf.advance(XferResult::Read(&got))
                        }
                        _ => rf.advance(XferResult::Read(&got)),
                    }
                }
            };
            match step {
                Step::Next(x) => xfer = x,
                Step::Done(o) => return (o, writes),
            }
        }
    }

    #[test]
    fn flash_tp2_over_tp4() {
        stock_or_skip!(TP2, "tp2.cyacd");
        stock_or_skip!(TP4, "tp4.cyacd");
        let tp2 = rows(TP2);
        let mut sim = Sim::new(&rows(TP4));
        for r in &tp2 {
            let (o, w) = drive(&mut sim, r, Fault::None);
            assert_eq!(o, RowOutcome::Ok { cks: r.verify_cks() }, "row {}", r.row);
            assert_eq!(w, [1, 1, 1]);
        }
        for r in &tp2 {
            assert_eq!(sim.flash[r.row as usize], r.data, "row {}", r.row);
        }
    }

    #[test]
    fn row_flash_refuses_bootloader_rows() {
        stock_or_skip!(TP2, "tp2.cyacd");
        let r = &rows(TP2)[0];
        assert!(RowFlash::new(73, &r.data).is_err());
        assert!(RowFlash::new(0, &r.data).is_err());
        assert!(RowFlash::new(256, &r.data).is_err());
    }

    #[test]
    fn row_flash_failures() {
        stock_or_skip!(TP2, "tp2.cyacd");
        let r = rows(TP2)[0];
        let mut sim = Sim::new(&[]);
        sim.min_row = 100;
        let (o, w) = drive(&mut sim, &r, Fault::None);
        assert_eq!(o, RowOutcome::Status { phase: Phase::ProgramRow, code: 0x0A });
        assert_eq!(w, [1, 1, 0]);

        for ph in [Phase::SendData, Phase::ProgramRow, Phase::VerifyRow] {
            for f in [Fault::LostWrite(ph), Fault::LostRead(ph)] {
                let mut sim = Sim::new(&[]);
                let (o, w) = drive(&mut sim, &r, f);
                assert_eq!(o, RowOutcome::Lost { phase: ph });
                assert!(w.iter().all(|&n| n <= 1));
            }
        }

        let mut sim = Sim::new(&[]);
        let (o, w) = drive(&mut sim, &r, Fault::Corrupt);
        assert_eq!(o, RowOutcome::BadReply { phase: Phase::ProgramRow, err: ReplyError::Checksum });
        assert_eq!(w, [1, 1, 0]);

        let mut sim = Sim::new(&[]);
        let (o, _) = drive(&mut sim, &r, Fault::Blank);
        assert_eq!(o, RowOutcome::BadReply { phase: Phase::SendData, err: ReplyError::NoResponse });

        let mut sim = Sim::new(&[]);
        sim.flip_on_prog = true;
        let (o, _) = drive(&mut sim, &r, Fault::None);
        assert_eq!(o, RowOutcome::Mismatch { got: r.verify_cks().wrapping_sub(1), want: r.verify_cks() });
    }
}
