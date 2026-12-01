//! PFU firmware container (`PD-ID100_*.bin`) parsing, matching the vendor
//! tool's `GetFirmDataSize` / `GetFirmPosition` / `GetFirmData`.
//!
//! Layout: six records in order MCU, BT, TP1..TP4. Each record is a 16-byte
//! header followed by a payload padded up to a 16-byte boundary. The payload
//! length is a big-endian u32 at header offset +12. The MCU payload is the
//! image flashed to 0x08008400.

use anyhow::{bail, Context, Result};

pub const SECTION_NAMES: [&str; 6] = ["MCU", "BT", "TP1", "TP2", "TP3", "TP4"];

#[derive(Clone, Debug)]
pub struct Section {
    pub name: &'static str,
    pub header: String,
    pub offset: usize,
    pub size: usize,
}

fn pad16(n: usize) -> usize {
    n.next_multiple_of(16)
}

pub fn parse(raw: &[u8]) -> Result<Vec<Section>> {
    let mut out = Vec::with_capacity(6);
    let mut off = 0usize;
    for name in SECTION_NAMES {
        if off + 16 > raw.len() {
            bail!(
                "container truncated: section {name} header at 0x{off:x} past end 0x{:x}",
                raw.len()
            );
        }
        let len = u32::from_be_bytes([raw[off + 12], raw[off + 13], raw[off + 14], raw[off + 15]])
            as usize;
        let payload = off + 16;
        if payload + len > raw.len() {
            bail!("container truncated: section {name} payload 0x{payload:x}+0x{len:x} past end 0x{:x}", raw.len());
        }
        let header: String = raw[off..off + 12]
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        out.push(Section {
            name,
            header,
            offset: payload,
            size: len,
        });
        off = payload + pad16(len);
    }
    Ok(out)
}

/// Return a named section (`MCU`/`MAIN`, `BT`, `TP1`..`TP4`, case-insensitive) as a slice of `raw`.
pub fn section<'a>(raw: &'a [u8], sections: &[Section], name: &str) -> Result<&'a [u8]> {
    let upper = name.to_ascii_uppercase();
    let want = match upper.as_str() {
        "MAIN" => "MCU",
        other => other,
    };
    let s = sections
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(want))
        .with_context(|| {
            format!(
                "unknown section '{name}' (expected one of: {})",
                SECTION_NAMES.join(", ")
            )
        })?;
    Ok(&raw[s.offset..s.offset + s.size])
}

/// Return the MCU app image (container section 0) as a slice of `raw`.
pub fn mcu_section<'a>(raw: &'a [u8], sections: &[Section]) -> Result<&'a [u8]> {
    section(raw, sections, "MCU")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hdr(tag: &[u8], len: u32) -> Vec<u8> {
        let mut h = vec![0u8; 16];
        h[..tag.len()].copy_from_slice(tag);
        h[12..16].copy_from_slice(&len.to_be_bytes());
        h
    }

    #[test]
    fn parses_six_sections_with_padding() {
        let mut raw = Vec::new();
        let sizes = [20u32, 16, 16, 16, 16, 16]; // 20 forces padding to 32
        let tags: [&[u8]; 6] = [b"MAIN", b"BT  ", b"TP1 ", b"TP2 ", b"TP3 ", b"TP4 "];
        for i in 0..6 {
            raw.extend_from_slice(&hdr(tags[i], sizes[i]));
            raw.extend_from_slice(&vec![0xABu8; pad16(sizes[i] as usize)]);
        }
        let s = parse(&raw).unwrap();
        assert_eq!(s.len(), 6);
        assert_eq!(s[0].name, "MCU");
        assert_eq!(s[0].header, "MAIN");
        assert_eq!(s[0].offset, 16);
        assert_eq!(s[0].size, 20);
        // section 1: header at 48 (16 + padded(20)=32), payload at 64
        assert_eq!(s[1].offset, 64);
        let mcu = mcu_section(&raw, &s).unwrap();
        assert_eq!(mcu.len(), 20);
        assert_eq!(section(&raw, &s, "main").unwrap().len(), 20);
        assert_eq!(section(&raw, &s, "bt").unwrap().len(), 16);
        assert_eq!(section(&raw, &s, "TP4").unwrap().len(), 16);
        assert!(section(&raw, &s, "NOPE").is_err());
    }

    #[test]
    fn rejects_truncated() {
        let raw = hdr(b"MAIN", 1000);
        assert!(parse(&raw).is_err());
    }
}
