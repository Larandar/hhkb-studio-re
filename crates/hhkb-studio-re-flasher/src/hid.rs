//! Minimal Linux hidraw access: enumerate `/sys/class/hidraw`, match an
//! [`Interface`] by VID:PID and report-descriptor prefix, send output reports,
//! and read input reports with a timeout.
//!
//! Pure std rather than hidapi: firmup needs descriptor-prefix matching and has
//! to follow the device across its `0B 02` re-enumeration (04fe:0016 to
//! 04fe:0015), which hidapi's abstraction hides. A reader thread and a channel
//! give the receive timeout without non-blocking fd handling.

use crate::protocol::Interface;
use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use tracing::{debug, trace};

/// A hidraw node as sysfs describes it.
#[derive(Clone, Debug)]
pub struct Found {
    /// `/dev/hidrawN`.
    pub node: String,
    pub vid: u16,
    pub pid: u16,
    pub desc_prefix: [u8; 3],
    /// Largest report payload, without the report-id byte.
    pub report_len: usize,
}

impl Found {
    pub fn is(&self, i: &Interface) -> bool {
        self.vid == i.vid && self.pid == i.pid && self.desc_prefix == i.desc_prefix
    }
}

/// Walk a HID report descriptor and return the largest report payload length
/// (count * size / 8) across its INPUT and OUTPUT main items.
fn descriptor_report_len(desc: &[u8]) -> usize {
    let (mut size, mut count, mut best) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < desc.len() {
        let b = desc[i];
        let n = match b & 3 {
            3 => 4,
            k => k as usize,
        };
        let val = desc
            .get(i + 1..i + 1 + n)
            .map(|s| {
                s.iter()
                    .rev()
                    .fold(0usize, |v, &byte| v << 8 | byte as usize)
            })
            .unwrap_or(0);
        match ((b >> 2) & 3, (b >> 4) & 0xf) {
            (1, 7) => size = val,                            // global: Report Size
            (1, 9) => count = val,                           // global: Report Count
            (0, 8 | 9) => best = best.max(count * size / 8), // main: INPUT / OUTPUT
            _ => {}
        }
        i += 1 + n;
    }
    best
}

/// Parse a sysfs device name like `0003:04FE:0016.000E` into VID and PID.
fn parse_ids(base: &str) -> Option<(u16, u16)> {
    let mut parts = base.split(':');
    let _bus = parts.next()?;
    let vid = u16::from_str_radix(parts.next()?, 16).ok()?;
    let pid = u16::from_str_radix(parts.next()?.split('.').next()?, 16).ok()?;
    Some((vid, pid))
}

/// Every hidraw node whose sysfs entry parses, sorted by node.
pub fn enumerate() -> Result<Vec<Found>> {
    let mut out = Vec::new();
    for entry in fs::read_dir("/sys/class/hidraw").context("read /sys/class/hidraw")? {
        let entry = entry?;
        let dev = entry.path().join("device");
        let Ok(real) = fs::read_link(&dev) else {
            continue;
        };
        let Some((vid, pid)) = real
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(parse_ids)
        else {
            continue;
        };
        let desc = fs::read(dev.join("report_descriptor")).unwrap_or_default();
        let mut desc_prefix = [0u8; 3];
        let k = desc.len().min(3);
        desc_prefix[..k].copy_from_slice(&desc[..k]);
        out.push(Found {
            node: format!("/dev/{}", entry.file_name().to_string_lossy()),
            vid,
            pid,
            desc_prefix,
            report_len: descriptor_report_len(&desc),
        });
    }
    out.sort_by(|a, b| a.node.cmp(&b.node));
    Ok(out)
}

pub fn find(i: &Interface) -> Result<Option<Found>> {
    Ok(enumerate()?.into_iter().find(|f| f.is(i)))
}

/// Poll enumeration until `i` appears, or time out.
pub fn wait_for(i: &Interface, timeout: Duration) -> Result<Found> {
    let start = Instant::now();
    loop {
        if let Some(f) = find(i)? {
            return Ok(f);
        }
        if start.elapsed() > timeout {
            bail!(
                "timed out waiting for {:04x}:{:04x} (descriptor {:02x?})",
                i.vid,
                i.pid,
                i.desc_prefix
            );
        }
        thread::sleep(Duration::from_millis(200));
    }
}

/// An open hidraw node; with a reader, it can also receive with a timeout.
pub struct HidDev {
    file: fs::File,
    rx: Option<Receiver<std::io::Result<Vec<u8>>>>,
    report_len: usize,
    node: String,
}

impl HidDev {
    /// Open for sending only.
    pub fn open(node: &str, report_len: usize) -> Result<Self> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .with_context(|| format!("open {node} (needs root or udev access)"))?;
        Ok(Self {
            file,
            rx: None,
            report_len,
            node: node.to_string(),
        })
    }

    /// Open for sending and receiving: a background thread reads reports.
    pub fn open_with_reader(node: &str, report_len: usize) -> Result<Self> {
        let mut dev = Self::open(node, report_len)?;
        let mut file = dev.file.try_clone().context("clone hidraw fd")?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = vec![0u8; report_len + 1];
            loop {
                match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Ok(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            }
        });
        dev.rx = Some(rx);
        Ok(dev)
    }

    /// Write one output report: report id `0x00`, then `payload` padded or
    /// truncated to the report length.
    pub fn send(&mut self, payload: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(self.report_len + 1);
        frame.push(0x00);
        frame.extend_from_slice(payload);
        frame.resize(self.report_len + 1, 0);
        trace!(node = %self.node, bytes = frame.len(), head = ?&frame[..frame.len().min(12)], "send");
        self.file
            .write_all(&frame)
            .with_context(|| format!("write report to {}", self.node))
    }

    /// Receive one input report within `timeout`.
    pub fn recv(&self, timeout: Duration) -> Result<Vec<u8>> {
        let rx = self
            .rx
            .as_ref()
            .ok_or_else(|| anyhow!("{} opened without a reader", self.node))?;
        match rx.recv_timeout(timeout) {
            Ok(Ok(mut r)) => {
                // Replies start 0xF6, never 0x00: a leading 0x00 is a report
                // id the kernel surfaced.
                if r.first() == Some(&0x00) {
                    r.remove(0);
                }
                trace!(node = %self.node, head = ?&r[..r.len().min(12)], "recv");
                Ok(r)
            }
            Ok(Err(e)) => Err(e).context("hidraw read"),
            Err(RecvTimeoutError::Timeout) => bail!("no reply within {timeout:?}"),
            Err(RecvTimeoutError::Disconnected) => bail!("reader thread ended (device gone?)"),
        }
    }

    /// Send a request and require the reply to start with `expect`.
    pub fn exchange(
        &mut self,
        payload: &[u8],
        expect: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        self.send(payload)?;
        let reply = self.recv(timeout)?;
        if !reply.starts_with(expect) {
            bail!(
                "unexpected reply: got {:02x?}, wanted prefix {:02x?}",
                &reply[..reply.len().min(expect.len() + 4)],
                expect
            );
        }
        debug!(prefix = ?expect, "reply ok");
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sysfs_ids() {
        assert_eq!(parse_ids("0003:04FE:0016.000E"), Some((0x04fe, 0x0016)));
        assert_eq!(parse_ids("garbage"), None);
    }

    #[test]
    fn report_len_from_a_vendor_descriptor() {
        // 06 00 ff (usage page 0xFF00), report size 8, report count 64, INPUT.
        let desc = [
            0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x75, 0x08, 0x95, 0x40, 0x81, 0x02, 0xc0,
        ];
        assert_eq!(descriptor_report_len(&desc), 64);
    }
}
