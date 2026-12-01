//! Studio firmup protocol frames, reversed from the HHKB Studio Keymap Tool
//! v1.1.2 (`KeyboardDriver.cs`). See `../../docs/firmup-protocol.md`.
//!
//! Every frame starts with a 4-byte header: lead byte (`0xF7` request, `0xF6`
//! reply), the command, its bitwise NOT, and the FirmType. On the wire each
//! report is `[0x00][payload]`; `hid.rs` adds the 0x00 (no report id).

/// A USB HID interface the flasher talks to: identity, the first three bytes
/// of its report descriptor (which tell sibling interfaces apart), and its
/// report payload length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    pub vid: u16,
    pub pid: u16,
    pub desc_prefix: [u8; 3],
    pub report_len: usize,
}

/// The application's raw-HID (VIA) interface, where `0B 02` enters firmup.
pub const APP: Interface = Interface {
    vid: 0x04fe,
    pid: 0x0016,
    desc_prefix: [0x06, 0x60, 0xff],
    report_len: 32,
};

/// PFU's HID bootloader, which the device re-enumerates as after `0B 02`.
pub const BOOT: Interface = Interface {
    vid: 0x04fe,
    pid: 0x0015,
    desc_prefix: [0x06, 0x00, 0xff],
    report_len: 64,
};

/// MCU app load address as FirmupStart transmits it (big-endian 0x08008400).
pub const MCU_ADDR: [u8; 4] = [0x08, 0x00, 0x84, 0x00];
/// Data bytes per FirmupSend packet for non-BT firmware (BT uses 32).
pub const MCU_CHUNK: usize = 56;

const REQUEST: u8 = 0xf7;
const REPLY: u8 = 0xf6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FirmType {
    Mcu = 0,
    Bt = 1,
    Tp1 = 2,
    Tp2 = 3,
    Tp3 = 4,
    Tp4 = 5,
}

/// A firmup request paired with the reply prefix the device must echo.
#[derive(Clone, Debug)]
pub struct Frame {
    pub payload: Vec<u8>,
    pub expect: Vec<u8>,
}

fn header(lead: u8, cmd: u8, ft: FirmType) -> [u8; 4] {
    [lead, cmd, !cmd, ft as u8]
}

/// `header ++ body`, zero-padded to `len` (unpadded when `len` is 0).
fn message(head: [u8; 4], body: &[&[u8]], len: usize) -> Vec<u8> {
    let mut m: Vec<u8> = head.into_iter().chain(body.concat()).collect();
    m.resize(m.len().max(len), 0);
    m
}

fn u24_be(n: u32) -> [u8; 3] {
    let [_, a, b, c] = n.to_be_bytes();
    [a, b, c]
}

/// 8-bit additive checksum: the only integrity check the firmup path has.
pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

/// `0B 02` (FirmupModeChange) on the app's raw-HID interface. The device
/// re-enumerates into PFU's HID bootloader. Write-only.
pub fn mode_change() -> Vec<u8> {
    let mut m = vec![0x0b, 0x02];
    m.resize(APP.report_len, 0);
    m
}

/// FirmupStart: `F7 31 CE <ft> <addr[4]> <size[3]>`; reply `F6 41 BE` echoing
/// the same body.
pub fn firmup_start(ft: FirmType, addr: [u8; 4], size: u32) -> Frame {
    let body: &[&[u8]] = &[&addr, &u24_be(size)];
    Frame {
        payload: message(header(REQUEST, 0x31, ft), body, BOOT.report_len),
        expect: message(header(REPLY, 0x41, ft), body, 0),
    }
}

/// FirmupSend: `F7 33 CC <ft> <pos[3]> <cks> <chunk..>`; reply
/// `F6 42 BD <ft> <pos + chunk.len()[3]> <cks>`.
pub fn firmup_send(ft: FirmType, pos: u32, chunk: &[u8]) -> Frame {
    let cks = checksum(chunk);
    let received = pos + chunk.len() as u32;
    Frame {
        payload: message(
            header(REQUEST, 0x33, ft),
            &[&u24_be(pos), &[cks], chunk],
            BOOT.report_len,
        ),
        expect: message(header(REPLY, 0x42, ft), &[&u24_be(received), &[cks]], 0),
    }
}

/// FirmupEnd (non-BT): `F7 34 CB <ft> <total-cks>`; reply `F6 44 BB <ft> <cks>`.
pub fn firmup_end(ft: FirmType, total_cks: u8) -> Frame {
    Frame {
        payload: message(header(REQUEST, 0x34, ft), &[&[total_cks]], BOOT.report_len),
        expect: message(header(REPLY, 0x44, ft), &[&[total_cks]], 0),
    }
}

/// ExitFirmup: `F7 63 9C <ft>`. Write-only: the vendor tool reads no reply for
/// the MCU.
pub fn exit_firmup(ft: FirmType) -> Vec<u8> {
    message(header(REQUEST, 0x63, ft), &[], BOOT.report_len)
}

/// The full MCU reflash sequence for an app image.
#[derive(Debug)]
pub struct McuPlan {
    pub size: u32,
    pub total_cks: u8,
    pub start: Frame,
    pub sends: Vec<Frame>,
    pub end: Frame,
    pub exit: Vec<u8>,
}

impl McuPlan {
    /// Data bytes in the final FirmupSend packet.
    pub fn last_chunk_len(&self) -> usize {
        self.size as usize - (self.sends.len() - 1) * MCU_CHUNK
    }
}

pub fn plan_mcu(image: &[u8]) -> McuPlan {
    let size = image.len() as u32;
    let total_cks = checksum(image);
    McuPlan {
        size,
        total_cks,
        start: firmup_start(FirmType::Mcu, MCU_ADDR, size),
        sends: image
            .chunks(MCU_CHUNK)
            .enumerate()
            .map(|(i, c)| firmup_send(FirmType::Mcu, (i * MCU_CHUNK) as u32, c))
            .collect(),
        end: firmup_end(FirmType::Mcu, total_cks),
        exit: exit_firmup(FirmType::Mcu),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_bytes_for_stock_size() {
        // 0x16A4E is the stock MCU size; pins the exact START payload.
        let f = firmup_start(FirmType::Mcu, MCU_ADDR, 0x0001_6a4e);
        assert_eq!(
            &f.payload[..11],
            &[0xf7, 0x31, 0xce, 0x00, 0x08, 0x00, 0x84, 0x00, 0x01, 0x6a, 0x4e]
        );
        assert_eq!(f.payload.len(), 64);
        assert_eq!(
            f.expect,
            [0xf6, 0x41, 0xbe, 0x00, 0x08, 0x00, 0x84, 0x00, 0x01, 0x6a, 0x4e]
        );
    }

    #[test]
    fn command_headers_match_the_vendor_tool() {
        let send = firmup_send(FirmType::Mcu, 0x000038, &[1, 2, 3]);
        assert_eq!(
            &send.payload[..8],
            &[0xf7, 0x33, 0xcc, 0x00, 0x00, 0x00, 0x38, 6]
        );
        assert_eq!(send.expect, [0xf6, 0x42, 0xbd, 0x00, 0x00, 0x00, 0x3b, 6]);
        let end = firmup_end(FirmType::Mcu, 0x55);
        assert_eq!(&end.payload[..5], &[0xf7, 0x34, 0xcb, 0x00, 0x55]);
        assert_eq!(end.expect, [0xf6, 0x44, 0xbb, 0x00, 0x55]);
        assert_eq!(&exit_firmup(FirmType::Mcu)[..4], &[0xf7, 0x63, 0x9c, 0x00]);
        assert_eq!(exit_firmup(FirmType::Mcu).len(), 64);
    }

    #[test]
    fn mode_change_is_0b02_32b() {
        let m = mode_change();
        assert_eq!(m.len(), 32);
        assert_eq!(&m[..2], &[0x0b, 0x02]);
    }

    #[test]
    fn plan_round_trips_the_image() {
        // Deterministic pseudo image the size of the stock MCU section.
        let n = 92750usize;
        let mut x = 0x2468u32;
        let img: Vec<u8> = (0..n)
            .map(|_| {
                x = x.wrapping_mul(1103515245).wrapping_add(12345);
                (x >> 16) as u8
            })
            .collect();
        let plan = plan_mcu(&img);
        assert_eq!(plan.size, 92750);
        assert_eq!(plan.sends.len(), 1657);
        assert_eq!(plan.last_chunk_len(), 14);

        let last = &plan.sends[1656];
        assert_eq!(&last.payload[..4], &[0xf7, 0x33, 0xcc, 0x00]);
        assert_eq!(&last.payload[4..7], &u24_be(1656 * 56));

        let reassembled: Vec<u8> = plan
            .sends
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.payload[8..8 + MCU_CHUNK.min(n - i * MCU_CHUNK)].to_vec())
            .collect();
        assert_eq!(reassembled, img);
        assert_eq!(plan.end.payload[4], checksum(&img));
    }

    #[test]
    fn checksum_wraps() {
        assert_eq!(checksum(&[0xff, 0x01]), 0x00);
        assert_eq!(checksum(&[0x7f, 0x80, 0x55]), 0x54);
    }
}
