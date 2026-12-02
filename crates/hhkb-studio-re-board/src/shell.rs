//! The AT shell on the USB serial console, shared by every image.
//!
//! Commands are `AT`, `AT+VERB` or `AT+VERB=a,b,c`, the verb
//! case-insensitive. Data comes back as `+TAG: key=value` lines; every reply
//! ends with `OK` or `ERROR: <reason>`.
//!
//! The common set is safe to run beside a live keyboard: chip state
//! (`INFO`), reads (`DUMP`), the pad I²C bus under its lease (`I2CLEASE`,
//! `SCAN`, `READ`), and the ways out (`BOOT`, `RESET`). An image adds its own
//! commands through [`Extra`]; the prober adds the pin diagnostics, which
//! reconfigure pins a running keyboard owns.

use core::fmt::Write as _;

use embassy_time::{Duration, Timer};

use crate::boot::{self, ResetCause};
use crate::console::Console;
use crate::{i2c, out};

/// What every AT command returns: `OK`, or `ERROR: <reason>`.
pub type Reply = Result<(), &'static str>;

/// Commands an image adds to the common set.
#[allow(async_fn_in_trait)]
pub trait Extra {
    /// `+HELP:` lines for the added commands, printed after `DUMP`'s.
    const HELP: &'static [&'static str];
    /// Runs `verb` (upper case) if this image has it; `None` if not.
    async fn run(&mut self, con: &mut Console<'_>, verb: &str, args: &[&str]) -> Option<Reply>;
}

/// No commands beyond the common set.
pub struct NoExtra;

impl Extra for NoExtra {
    const HELP: &'static [&'static str] = &[];
    async fn run(&mut self, _: &mut Console<'_>, _: &str, _: &[&str]) -> Option<Reply> {
        None
    }
}

const HELP_HEAD: &[&str] = &[
    "+HELP: AT+INFO                       chip, reset cause, option bytes, protection",
    "+HELP: AT+DUMP=<addr>,<len>          hex dump (flash/system/RAM); +CRC ends it",
];

const HELP_TAIL: &[&str] = &[
    "+HELP: AT+I2CLEASE=<ms>              take the pad I2C bus for ms (decimal); 0 releases",
    "+HELP: AT+SCAN=<sda>,<scl>           I2C address probe 0x08..0x77 (needs a lease)",
    "+HELP: AT+READ=<sda>,<scl>,<addr>,<n>   read n bytes (<=32) from the device pointer",
    "+HELP: AT+WRRD=<sda>,<scl>,<addr>,<reg>,<n>   select 1B reg + repeated-START read",
    "+HELP: AT+I2CWATCH=<sda>,<scl>,<addr>,<n>[,<ms>]   stream +DATA on change until RX/lease",
    "+HELP: AT+REGWATCH=<sda>,<scl>,<addr>,<reg>,<n>[,<ms>]   stream +DATA from reg on change",
    "+HELP: AT+BOOT                       reset into PFU's bootloader (to flash another image)",
    "+HELP: AT+RESET | AT+RST             plain reset of the STM32 (pads and Bluetooth keep running)",
    "+HELP: replies end with OK or ERROR:<reason>. numbers hex, 0x optional. pins like PB7.",
];

// Registers `AT+INFO` reports (RM0394).
const FLASH_SIZE_KIB: u32 = 0x1FFF_75E0;
const SCB_VTOR: u32 = 0xE000_ED08;
const FLASH_OPTR: u32 = 0x4002_2020;
const FLASH_PCROP1SR: u32 = 0x4002_2024;
const FLASH_PCROP1ER: u32 = 0x4002_2028;
const FLASH_WRP1AR: u32 = 0x4002_202C;
const FLASH_WRP1BR: u32 = 0x4002_2030;

/// Strip the `AT`/`AT+` prefix (case-insensitive). `Some("")` for a bare `AT`
/// presence check, `Some("INFO")` / `Some("DUMP=..")` for a command, `None`
/// when the line is not an AT command.
fn at_body(line: &str) -> Option<&str> {
    let l = line.trim();
    if !l.get(..2)?.eq_ignore_ascii_case("AT") {
        return None;
    }
    match &l[2..] {
        "" => Some(""),
        rest => rest.strip_prefix('+'),
    }
}

/// `s` in ASCII upper case, or `None` when it is longer than `N`.
fn upper<const N: usize>(s: &str) -> Option<heapless::String<N>> {
    let mut u = heapless::String::new();
    for c in s.chars() {
        u.push(c.to_ascii_uppercase()).ok()?;
    }
    Some(u)
}

/// A hex number, `0x` optional.
pub fn parse_hex(s: Option<&str>) -> Option<u32> {
    let s = s?;
    let digits = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(digits, 16).ok()
}

/// Serves the console forever: one AT command per line.
pub async fn run<E: Extra>(con: &mut Console<'_>, cause: ResetCause, extra: &mut E) -> ! {
    loop {
        con.wait_connection().await;
        while let Some(line) = con.read_line().await {
            let Some(body) = at_body(&line) else {
                con.line("ERROR: not an AT command (try AT+HELP)").await;
                continue;
            };
            if body.is_empty() {
                con.line("OK").await;
                continue;
            }
            let (verb, arg) = body.split_once('=').unwrap_or((body, ""));
            let args: heapless::Vec<&str, 8> = arg
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(8)
                .collect();
            let a = |i: usize| args.get(i).copied();
            let verb = upper::<16>(verb).unwrap_or_default();
            let result = match verb.as_str() {
                "HELP" => help::<E>(con).await,
                "INFO" => info(con, cause).await,
                "DUMP" => dump(con, a(0), a(1)).await,
                "I2CLEASE" => i2c::lease_cmd(con, a(0)).await,
                "SCAN" => i2c::scan(con, a(0), a(1)).await,
                "READ" => i2c::read(con, a(0), a(1), a(2), a(3)).await,
                "WRRD" => i2c::wrrd(con, a(0), a(1), a(2), a(3), a(4)).await,
                "I2CWATCH" => i2c::watch(con, a(0), a(1), a(2), a(3), a(4)).await,
                "REGWATCH" => i2c::reg_watch(con, a(0), a(1), a(2), a(3), a(4), a(5)).await,
                "BOOT" => {
                    acknowledge(con).await;
                    boot::enter_pfu_bootloader()
                }
                "RESET" | "RST" => {
                    acknowledge(con).await;
                    boot::system_reset()
                }
                v => extra
                    .run(con, v, &args)
                    .await
                    .unwrap_or(Err("unknown command (try AT+HELP)")),
            };
            match result {
                Ok(()) => con.line("OK").await,
                Err(e) => out!(con, "ERROR: {}", e),
            }
        }
    }
}

async fn help<E: Extra>(con: &mut Console<'_>) -> Reply {
    for l in HELP_HEAD.iter().chain(E::HELP).chain(HELP_TAIL) {
        con.line(l).await;
    }
    Ok(())
}

/// `OK` for a command that resets the chip, with time for the host to read it.
async fn acknowledge(con: &mut Console<'_>) {
    con.line("OK").await;
    Timer::after(Duration::from_millis(100)).await;
}

fn reg(addr: u32) -> u32 {
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

async fn info(con: &mut Console<'_>, cause: ResetCause) -> Reply {
    out!(con, "+INFO: version={}", env!("CARGO_PKG_VERSION"));
    out!(con, "+INFO: uid={}", embassy_stm32::uid::uid_hex());
    out!(con, "+INFO: flash_kib={}", reg(FLASH_SIZE_KIB) & 0xFFFF);
    out!(con, "+INFO: vtor={:08x}", reg(SCB_VTOR));
    out!(con, "+INFO: rcc_csr={:08x}", cause.csr);
    out!(con, "+INFO: own_watchdog={}", cause.own_watchdog);
    let optr = reg(FLASH_OPTR);
    let rdp = match optr & 0xFF {
        0xAA => 0,
        0xCC => 2,
        _ => 1,
    };
    out!(con, "+INFO: optr={:08x}", optr);
    out!(con, "+INFO: rdp={}", rdp);
    out!(con, "+INFO: pcrop1sr={:08x}", reg(FLASH_PCROP1SR));
    out!(con, "+INFO: pcrop1er={:08x}", reg(FLASH_PCROP1ER));
    out!(con, "+INFO: wrp1ar={:08x}", reg(FLASH_WRP1AR));
    out!(con, "+INFO: wrp1br={:08x}", reg(FLASH_WRP1BR));
    Ok(())
}

/// Address ranges that are safe to read: main flash, system memory with OTP
/// and option bytes, RAM. Anything else could bus-fault.
fn readable(addr: u32, len: u32) -> bool {
    const RANGES: [(u32, u32); 3] = [
        (0x0800_0000, 0x0804_0000),
        (0x1FFF_0000, 0x1FFF_7810),
        (0x2000_0000, 0x2001_0000),
    ];
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    len > 0 && RANGES.iter().any(|&(lo, hi)| addr >= lo && end <= hi)
}

/// One byte into a reflected CRC-32 (IEEE, as zlib's `crc32`).
fn crc32_byte(crc: u32, byte: u8) -> u32 {
    (0..8).fold(crc ^ byte as u32, |c, _| {
        if c & 1 != 0 {
            (c >> 1) ^ 0xEDB8_8320
        } else {
            c >> 1
        }
    })
}

/// Longest wait for the host to take one dump line.
const DUMP_LINE_TIMEOUT: Duration = Duration::from_secs(2);

async fn dump(con: &mut Console<'_>, addr: Option<&str>, len: Option<&str>) -> Reply {
    let (Some(addr), Some(len)) = (parse_hex(addr), parse_hex(len)) else {
        return Err("usage: AT+DUMP=<addr>,<len>");
    };
    if !readable(addr, len) {
        return Err("outside flash, system memory and RAM");
    }
    let mut crc = 0xFFFF_FFFFu32;
    for start in (addr..addr + len).step_by(32) {
        let n = (addr + len - start).min(32);
        // "+DUMP: <addr> <contiguous hex>": no inner spaces, so the hex parses
        // as one token.
        let mut s: heapless::String<96> = heapless::String::new();
        let _ = write!(s, "+DUMP: {:08x} ", start);
        for a in start..start + n {
            let b = unsafe { core::ptr::read_volatile(a as *const u8) };
            let _ = write!(s, "{:02x}", b);
            crc = crc32_byte(crc, b);
        }
        // A dump with a hole is worse than none: stop at the first line the
        // host does not take.
        if !con.try_line(&s, DUMP_LINE_TIMEOUT).await {
            return Err("host stopped reading; dump incomplete");
        }
    }
    out!(con, "+CRC: crc32={:08x} len={:x}", !crc, len);
    Ok(())
}
