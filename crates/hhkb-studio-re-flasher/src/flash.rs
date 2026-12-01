//! The staged MCU reflash over HID. Everything that touches the device goes
//! through here; the pure logic is in `protocol` and `container`.

use crate::hid::{self, HidDev};
use crate::protocol::{self, McuPlan, APP, BOOT};
use anyhow::{Context, Result};
use std::time::Duration;
use tracing::{info, warn};

/// Per-report reply timeout. Like the vendor tool there is no retry: one bad
/// or late reply aborts the firmup, and the device stays in the bootloader,
/// which a second flash recovers from.
const IO_TIMEOUT: Duration = Duration::from_millis(3000);
const REENUM_TIMEOUT: Duration = Duration::from_secs(15);

/// List HID interfaces and the current mode.
pub fn info() -> Result<()> {
    let found = hid::enumerate()?;
    for f in &found {
        let role = match () {
            _ if f.is(&APP) => "  <- app raw-HID (firmup entry)",
            _ if f.is(&BOOT) => "  <- PFU HID bootloader",
            _ => "",
        };
        println!(
            "{}  {:04x}:{:04x}  desc[{}]  report={}B{role}",
            f.node,
            f.vid,
            f.pid,
            hex(&f.desc_prefix),
            f.report_len
        );
    }
    let mode = match (
        found.iter().any(|f| f.is(&APP)),
        found.iter().any(|f| f.is(&BOOT)),
    ) {
        (true, _) => "APPLICATION (04fe:0016), ready for firmup entry",
        (false, true) => "BOOTLOADER (04fe:0015), already in firmup; power-cycle to exit",
        _ => "keyboard not found",
    };
    println!("\nmode: {mode}");
    Ok(())
}

/// Print the plan without touching the device.
pub fn dry_run(plan: &McuPlan) {
    let last = &plan.sends[plan.sends.len() - 1];
    println!("MCU reflash plan (no device I/O):");
    println!("  image size     : {} (0x{:X}) bytes", plan.size, plan.size);
    println!(
        "  packets        : {} (chunk {}, last {})",
        plan.sends.len(),
        protocol::MCU_CHUNK,
        plan.last_chunk_len()
    );
    println!("  total checksum : 0x{:02X}", plan.total_cks);
    println!("  START : 00 {}", hex(&plan.start.payload[..11]));
    println!("  SEND0 : 00 {} ...", hex(&plan.sends[0].payload[..12]));
    println!("  SENDn : 00 {} ...", hex(&last.payload[..12]));
    println!("  END   : 00 {}", hex(&plan.end.payload[..5]));
    println!("  EXIT  : 00 {}", hex(&plan.exit[..4]));
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// PFU's bootloader, entered through the stock app's `0B 02` unless the device
/// is there already (a custom image sent it with `AT+BOOT`, or a key was held
/// at power-on).
fn reach_bootloader() -> Result<hid::Found> {
    if let Some(boot) = hid::find(&BOOT)? {
        info!(node = %boot.node, "already in PFU bootloader");
        return Ok(boot);
    }
    let app = hid::find(&APP)?.context(
        "keyboard in neither application mode (04fe:0016) nor PFU's bootloader (04fe:0015)",
    )?;
    info!(node = %app.node, "entering firmup: sending 0B 02");
    HidDev::open(&app.node, APP.report_len)?.send(&protocol::mode_change())?;
    info!("waiting for PFU bootloader 04fe:0015 ...");
    hid::wait_for(&BOOT, REENUM_TIMEOUT)
}

/// Reach the bootloader, flash the MCU image, exit. Writes to the device.
#[tracing::instrument(skip(image), fields(size = image.len()))]
pub fn flash_mcu(image: &[u8]) -> Result<()> {
    let plan = protocol::plan_mcu(image);

    let boot = reach_bootloader()?;
    if boot.report_len != BOOT.report_len {
        warn!(
            got = boot.report_len,
            "bootloader report length unexpected (continuing)"
        );
    }
    info!(node = %boot.node, "bootloader up");
    let mut dev = HidDev::open_with_reader(&boot.node, BOOT.report_len)?;

    info!("FirmupStart (MCU @ 0x08008400, {} bytes)", plan.size);
    dev.exchange(&plan.start.payload, &plan.start.expect, IO_TIMEOUT)
        .context("FirmupStart rejected")?;

    let n = plan.sends.len();
    for (i, f) in plan.sends.iter().enumerate() {
        dev.exchange(&f.payload, &f.expect, IO_TIMEOUT)
            .with_context(|| format!("FirmupSend packet {i}/{n} failed"))?;
        if i % 200 == 0 || i == n - 1 {
            info!("sent {}/{} packets ({}%)", i + 1, n, (i + 1) * 100 / n);
        }
    }

    // The device checks the whole-image checksum here.
    info!("FirmupEnd (checksum 0x{:02X})", plan.total_cks);
    dev.exchange(&plan.end.payload, &plan.end.expect, IO_TIMEOUT)
        .context("FirmupEnd rejected (image checksum mismatch?)")?;

    info!("ExitFirmup");
    dev.send(&plan.exit)?;

    println!("\nMCU flash complete. Power-cycle: unplug, wait 5 s, replug.");
    println!("If 04fe:0016 does not come back, flash again: the bootloader persists.");
    Ok(())
}
