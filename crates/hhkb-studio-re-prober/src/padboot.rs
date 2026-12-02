//! `AT+PADID` and the Front Left pad bootloader commands (`AT+PADBL*`,
//! `AT+PADINTHOLD`). Packets, replies and the safety gate live in
//! `hhkb_studio_re_proto::padboot`; the spec is `docs/pad-flasher.md`.
//!
//! Only Front Left (`0x09`) ever gets a bootloader packet, and only after the
//! gate has seen its application report pad id `0x22` and then a valid Enter
//! reply. Every refusal happens before the bus is taken. Transfers use
//! [`PadBus`], which never abandons a stretched clock, and are never wrapped
//! in a timeout.

use core::fmt::Write as _;

use embassy_time::{Duration, Timer};
use hhkb_studio_re_board::console::Console;
use hhkb_studio_re_board::gpio::{Pin, Pull, pb};
use hhkb_studio_re_board::i2c::{PadBus, PadBusError};
use hhkb_studio_re_board::shell::{Reply, parse_hex};
use hhkb_studio_re_proto::hex::parse_hex_bytes;
use hhkb_studio_re_proto::padboot::{
    self as proto, ADDR_NACK_RETRIES, ADDR_NACK_RETRY_MS, BASE_PACKET_LEN, Cmd, ENTRY_WAIT_MS,
    ENTRY_WRITE, EnterInfo, FRONT_LEFT_ADDR, Gate, Packet, Phase, READ_SETTLE_MS, Refusal,
    Reply as BlReply, ReplyError, RowFlash, Step, WRITE_SETTLE_MS, Xfer, row_checksum8,
};

type Line = heapless::String<200>;

pub struct PadBoot {
    gate: Gate,
    row: [u8; 64],
    /// One bit per byte of `row` that `AT+PADBLDATA` has written.
    loaded: u64,
}

impl PadBoot {
    pub fn new() -> Self {
        Self {
            gate: Gate::new(),
            row: [0; 64],
            loaded: 0,
        }
    }

    fn clear_row(&mut self) {
        self.row = [0; 64];
        self.loaded = 0;
    }

    /// Runs one of the pad commands. `verb` is upper case.
    pub async fn run(&mut self, con: &mut Console<'_>, verb: &str, args: &[&str]) -> Reply {
        match verb {
            "PADID" => pad_id(con, args).await,
            "PADBLENTER" => self.enter(con, args).await,
            "PADBLDATA" => self.data(con, args).await,
            "PADBLPROG" => {
                let r = self.prog(con, args).await;
                self.clear_row();
                r
            }
            "PADBLVERIFY" => self.verify(con, args).await,
            "PADBLSIZE" => {
                let addr = addr_arg(args, "usage: AT+PADBLSIZE=09")?;
                self.simple(con, addr, Cmd::GetFlashSize, None, proto::get_flash_size(), 1500)
                    .await
            }
            "PADBLCSUM" => {
                let addr = addr_arg(args, "usage: AT+PADBLCSUM=09")?;
                self.simple(con, addr, Cmd::VerifyChecksum, None, proto::verify_checksum(), 1500)
                    .await
            }
            "PADBLMETA" => {
                let addr = addr_arg(args, "usage: AT+PADBLMETA=09")?;
                self.simple(con, addr, Cmd::GetMetadata, None, proto::get_metadata(), 1500)
                    .await
            }
            "PADBLEXIT" => self.exit(con, args).await,
            "PADINTHOLD" => int_hold(args).await,
            _ => Err("unknown pad command"),
        }
    }

    async fn enter(&mut self, con: &mut Console<'_>, args: &[&str]) -> Reply {
        const USAGE: &str = "usage: AT+PADBLENTER=09[,resume]";
        let addr = parse_u8(args.first().copied()).ok_or(USAGE)?;
        let resume = match args.get(1).copied() {
            None => false,
            Some(s) if s.eq_ignore_ascii_case("resume") && args.len() == 2 => true,
            Some(_) => return Err(USAGE),
        };
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft.message());
        }
        self.clear_row();
        let mut bus = PadBus::take(con, Duration::from_millis(4000)).await?;
        if !resume {
            let mut id = [0u8; 1];
            txn(&mut bus, addr, &[0x06], &mut id).await?;
            let s = line_of(format_args!(
                "+PADBL: op=id addr=0x{:02x} padid=0x{:02x}",
                addr, id[0]
            ));
            con.line(&s).await;
            self.gate
                .allow_entry(addr, id[0])
                .map_err(Refusal::message)?;
            txn(&mut bus, addr, &ENTRY_WRITE, &mut []).await?;
            self.gate.entry_written();
            let mut s = Line::new();
            let _ = write!(s, "+PADBL: op=entry addr=0x{:02x}", addr);
            con.line(&s).await;
            Timer::after(Duration::from_millis(ENTRY_WAIT_MS as u64)).await;
        }
        self.gate
            .allow_enter(addr, resume)
            .map_err(Refusal::message)?;
        let mut rd = [0u8; 64];
        let n = Cmd::Enter.reply_len();
        xfer(&mut bus, addr, Xfer::Write(proto::enter()), &mut rd).await?;
        xfer(&mut bus, addr, Xfer::Read(n), &mut rd).await?;
        drop(bus);

        let dec = proto::decode(&rd[..n], n - BASE_PACKET_LEN);
        let mut s = head("enter", addr, None, &dec);
        let result = match &dec {
            Ok(r) if r.status == 0 => match EnterInfo::parse(r.data) {
                Some(info) => {
                    let _ = write!(
                        s,
                        " silicon=0x{:08x} rev=0x{:02x} blver={:02x}{:02x}{:02x}",
                        info.silicon_id,
                        info.silicon_rev,
                        info.bl_version[0],
                        info.bl_version[1],
                        info.bl_version[2]
                    );
                    match self.gate.enter_reply(&info) {
                        Ok(()) => "ok",
                        Err(_) => {
                            // Not the expected chip, but a bootloader: let
                            // Exit send it back to its application.
                            self.gate.bootloader_answered(false);
                            "wrongsilicon"
                        }
                    }
                }
                None => "framing",
            },
            Ok(_) => {
                // Well framed, error status: a bootloader is there. Keep the
                // session, let Exit through, and let Get Flash Size confirm
                // a resumed session.
                self.gate.bootloader_answered(true);
                "status"
            }
            Err(e) => {
                // Nothing a bootloader would send: the pad may be running its
                // application, where further packets are register writes.
                self.gate.exited();
                e.name()
            }
        };
        tail(&mut s, result, Some(&rd[..n]));
        con.line(&s).await;
        Ok(())
    }

    async fn data(&mut self, con: &mut Console<'_>, args: &[&str]) -> Reply {
        const USAGE: &str = "usage: AT+PADBLDATA=<off>,<hex>  (off 00..3f, up to 32 bytes)";
        let off = parse_hex(args.first().copied())
            .filter(|&o| o <= 0x3f)
            .ok_or(USAGE)? as usize;
        let mut tmp = [0u8; 32];
        let n = parse_hex_bytes(args.get(1).ok_or(USAGE)?, &mut tmp).map_err(|_| USAGE)?;
        if args.len() != 2 || off + n > 64 {
            return Err(USAGE);
        }
        self.row[off..off + n].copy_from_slice(&tmp[..n]);
        for i in off..off + n {
            self.loaded |= 1 << i;
        }
        let s = line_of(format_args!(
            "+PADBLDATA: off=0x{:02x} n={} loaded={}",
            off,
            n,
            self.loaded.count_ones()
        ));
        con.line(&s).await;
        Ok(())
    }

    async fn prog(&mut self, con: &mut Console<'_>, args: &[&str]) -> Reply {
        const USAGE: &str = "usage: AT+PADBLPROG=09,<row>,<cks>";
        let addr = parse_u8(args.first().copied()).ok_or(USAGE)?;
        let row = parse_hex(args.get(1).copied()).ok_or(USAGE)?;
        let cks = parse_u8(args.get(2).copied()).ok_or(USAGE)?;
        if args.len() != 3 {
            return Err(USAGE);
        }
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft.message());
        }
        let row = u16::try_from(row)
            .ok()
            .filter(|&r| r <= 0xff)
            .ok_or(Refusal::RowOutOfRange.message())?;
        for cmd in [Cmd::SendData, Cmd::ProgramRow] {
            self.gate
                .allow(addr, cmd, Some(row))
                .map_err(Refusal::message)?;
        }
        if self.loaded != u64::MAX {
            return Err("row buffer incomplete (AT+PADBLDATA)");
        }
        if row_checksum8(&self.row) != cks {
            return Err("row data checksum mismatch");
        }
        let mut flash = RowFlash::new(row, &self.row).map_err(Refusal::message)?;
        let mut bus = PadBus::take(con, Duration::from_millis(2000)).await?;
        let mut rd = [0u8; 64];
        let mut step = Step::Next(flash.start());
        while let Step::Next(x) = step {
            let phase = flash.phase();
            let n = xfer(&mut bus, addr, x, &mut rd).await?;
            let Xfer::Read(_) = x else {
                step = flash.advance(proto::XferResult::Wrote);
                continue;
            };
            let raw = &rd[..n];
            step = flash.advance(proto::XferResult::Read(raw));
            let dec = proto::decode(raw, usize::from(phase == Phase::VerifyRow));
            let op = match phase {
                Phase::SendData => "send",
                Phase::ProgramRow => "prog",
                Phase::VerifyRow => "verify",
            };
            let mut s = head(op, addr, Some(row), &dec);
            let result = match step {
                Step::Next(_) => "ok",
                Step::Done(proto::RowOutcome::Ok { .. }) => "ok",
                Step::Done(proto::RowOutcome::Mismatch { .. }) => "mismatch",
                Step::Done(proto::RowOutcome::Status { .. }) => "status",
                Step::Done(proto::RowOutcome::BadReply { err, .. }) => err.name(),
                Step::Done(proto::RowOutcome::Lost { .. }) => "noreply",
            };
            if let (Phase::VerifyRow, Ok(r)) = (phase, &dec) {
                if let [got] = r.data {
                    let _ = write!(s, " cks=0x{:02x} want=0x{:02x}", got, row_checksum8(&self.row));
                }
            }
            tail(&mut s, result, Some(raw));
            con.line(&s).await;
        }
        Ok(())
    }

    async fn verify(&mut self, con: &mut Console<'_>, args: &[&str]) -> Reply {
        const USAGE: &str = "usage: AT+PADBLVERIFY=09,<row>  (row 00..ff)";
        let addr = parse_u8(args.first().copied()).ok_or(USAGE)?;
        let row = parse_u8(args.get(1).copied()).ok_or(USAGE)?;
        if args.len() != 2 {
            return Err(USAGE);
        }
        let row = u16::from(row);
        self.simple(
            con,
            addr,
            Cmd::VerifyRow,
            Some(row),
            proto::verify_row(row),
            1500,
        )
        .await
    }

    /// One write plus one reply read, judged and printed as a `+PADBL` line.
    async fn simple(
        &mut self,
        con: &mut Console<'_>,
        addr: u8,
        cmd: Cmd,
        row: Option<u16>,
        pkt: Packet,
        t_op_ms: u64,
    ) -> Reply {
        if addr != FRONT_LEFT_ADDR {
            return Err(Refusal::NotFrontLeft.message());
        }
        self.gate.allow(addr, cmd, row).map_err(Refusal::message)?;
        let mut bus = PadBus::take(con, Duration::from_millis(t_op_ms)).await?;
        let mut rd = [0u8; 64];
        let n = cmd.reply_len();
        xfer(&mut bus, addr, Xfer::Write(pkt), &mut rd).await?;
        xfer(&mut bus, addr, Xfer::Read(n), &mut rd).await?;
        drop(bus);

        let raw = &rd[..n];
        let dec = proto::decode(raw, n - BASE_PACKET_LEN);
        let mut s = head(cmd.name(), addr, row, &dec);
        let result = judge(&dec);
        if let Ok(r) = &dec {
            if r.status == 0 {
                match (cmd, r.data) {
                    (Cmd::VerifyRow, [cks]) => {
                        let _ = write!(s, " cks=0x{:02x}", cks);
                    }
                    (Cmd::GetFlashSize, [f0, f1, l0, l1]) => {
                        let first = u16::from_le_bytes([*f0, *f1]);
                        let last = u16::from_le_bytes([*l0, *l1]);
                        self.gate.flash_size_reply(first, last);
                        let _ = write!(s, " first=0x{:04x} last=0x{:04x}", first, last);
                    }
                    (Cmd::VerifyChecksum, [valid]) => {
                        let _ = write!(s, " valid=0x{:02x}", valid);
                    }
                    _ => {}
                }
            }
        }
        if cmd == Cmd::GetMetadata {
            tail(&mut s, result, None);
            if let Ok(r) = &dec {
                let _ = s.push_str(" data=");
                push_hex(&mut s, r.data);
            }
        } else {
            tail(&mut s, result, Some(raw));
        }
        con.line(&s).await;
        Ok(())
    }

    async fn exit(&mut self, con: &mut Console<'_>, args: &[&str]) -> Reply {
        let addr = addr_arg(args, "usage: AT+PADBLEXIT=09")?;
        self.gate
            .allow(addr, Cmd::Exit, None)
            .map_err(Refusal::message)?;
        let mut bus = PadBus::take(con, Duration::from_millis(1500)).await?;
        let mut rd = [0u8; 0];
        let sent = xfer(&mut bus, addr, Xfer::Write(proto::exit()), &mut rd).await;
        self.gate.exited();
        sent?;
        drop(bus);
        let s = line_of(format_args!("+PADBL: op=exit addr=0x{:02x} result=ok", addr));
        con.line(&s).await;
        Ok(())
    }
}

/// `AT+PADID=<addr>`: registers 0x00..0x1f of any pad, read-only.
async fn pad_id(con: &mut Console<'_>, args: &[&str]) -> Reply {
    const USAGE: &str = "usage: AT+PADID=<addr>  (08..0b)";
    let addr = parse_u8(args.first().copied()).ok_or(USAGE)?;
    if args.len() != 1 || !(0x08..=0x0b).contains(&addr) {
        return Err(USAGE);
    }
    let mut bus = PadBus::take(con, Duration::from_millis(1500)).await?;
    let mut regs = [0u8; 32];
    txn(&mut bus, addr, &[0x00], &mut regs).await?;
    drop(bus);
    let mut s = Line::new();
    let _ = write!(s, "+PADID: addr=0x{:02x} regs=", addr);
    push_hex(&mut s, &regs);
    con.line(&s).await;
    Ok(())
}

/// `AT+PADINTHOLD=09,<ms>`: hold Front Left's INT line (PB3) low. This is the
/// pin escape of the minimal pad image; it drives nothing else.
async fn int_hold(args: &[&str]) -> Reply {
    const USAGE: &str = "usage: AT+PADINTHOLD=09,<ms>  (ms decimal 1000..10000)";
    let addr = parse_u8(args.first().copied()).ok_or(USAGE)?;
    if addr != FRONT_LEFT_ADDR {
        return Err(Refusal::NotFrontLeft.message());
    }
    let ms = args
        .get(1)
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|ms| (1000..=10_000).contains(ms))
        .ok_or(USAGE)?;
    let _hold = IntHold::new(pb(3));
    Timer::after(Duration::from_millis(ms)).await;
    Ok(())
}

/// PB3 held low while alive; released on every exit path.
struct IntHold(Pin);

impl IntHold {
    fn new(pin: Pin) -> Self {
        pin.open_drain_low();
        Self(pin)
    }
}

impl Drop for IntHold {
    fn drop(&mut self) {
        self.0.input(Pull::None);
        self.0.release();
    }
}

fn parse_u8(s: Option<&str>) -> Option<u8> {
    parse_hex(s).and_then(|v| u8::try_from(v).ok())
}

/// The only argument, `addr`; any other address is refused before the bus.
fn addr_arg(args: &[&str], usage: &'static str) -> Result<u8, &'static str> {
    let addr = parse_u8(args.first().copied()).ok_or(usage)?;
    match args.len() == 1 {
        true if addr == FRONT_LEFT_ADDR => Ok(addr),
        true => Err(Refusal::NotFrontLeft.message()),
        false => Err(usage),
    }
}

/// One write or write-then-read transaction. A NACK of the first address is
/// retried (nothing was transferred). A data NACK, a NACK of the read address
/// (the write bytes are already in the pad) or a stuck bus never is.
async fn txn(
    bus: &mut PadBus,
    addr: u8,
    wr: &[u8],
    rd: &mut [u8],
) -> Result<(), &'static str> {
    let mut tries = 0u32;
    loop {
        let r = match rd.is_empty() {
            true => bus.write(addr, wr).await,
            false => bus.write_read(addr, wr, rd).await,
        };
        match r {
            Err(PadBusError::NoAck) if tries < ADDR_NACK_RETRIES as u32 => {
                tries += 1;
                Timer::after(Duration::from_millis(ADDR_NACK_RETRY_MS as u64)).await;
            }
            other => return other.map_err(PadBusError::message),
        }
    }
}

/// One protocol transfer plus its settle delay; returns the bytes read.
async fn xfer(
    bus: &mut PadBus,
    addr: u8,
    x: Xfer,
    rd: &mut [u8],
) -> Result<usize, &'static str> {
    match x {
        Xfer::Write(p) => {
            txn(bus, addr, p.as_bytes(), &mut []).await?;
            Timer::after(Duration::from_millis(WRITE_SETTLE_MS as u64)).await;
            Ok(0)
        }
        Xfer::Read(n) => {
            txn(bus, addr, &[0x00], &mut rd[..n]).await?;
            Timer::after(Duration::from_millis(READ_SETTLE_MS as u64)).await;
            Ok(n)
        }
    }
}

fn line_of(args: core::fmt::Arguments<'_>) -> Line {
    let mut s = Line::new();
    let _ = s.write_fmt(args);
    s
}

fn push_hex(s: &mut Line, bytes: &[u8]) {
    for b in bytes {
        let _ = write!(s, "{:02x}", b);
    }
}

/// `+PADBL: op=.. addr=.. [row=..] status=..`
fn head(op: &str, addr: u8, row: Option<u16>, dec: &Result<BlReply<'_>, ReplyError>) -> Line {
    let mut s = line_of(format_args!("+PADBL: op={} addr=0x{:02x}", op, addr));
    if let Some(row) = row {
        let _ = write!(s, " row=0x{:04x}", row);
    }
    match dec {
        Ok(r) => {
            let _ = write!(s, " status=0x{:02x}", r.status);
        }
        Err(_) => {
            let _ = s.push_str(" status=none");
        }
    }
    s
}

fn judge(dec: &Result<BlReply<'_>, ReplyError>) -> &'static str {
    match dec {
        Ok(r) if r.status == 0 => "ok",
        Ok(_) => "status",
        Err(e) => e.name(),
    }
}

fn tail(s: &mut Line, result: &str, raw: Option<&[u8]>) {
    let _ = write!(s, " result={}", result);
    if let Some(raw) = raw {
        let _ = s.push_str(" raw=");
        push_hex(s, raw);
    }
}
