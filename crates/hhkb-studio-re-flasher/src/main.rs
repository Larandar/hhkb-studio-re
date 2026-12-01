//! `hhkb-studio-re-flasher` CLI. `info`, `sections`, `extract` and `dry-run` never touch
//! the keyboard; `flash-mcu` writes to it only with `--execute`.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use hhkb_studio_re_flasher::{container, flash, protocol};
use std::path::{Path, PathBuf};
use tracing::warn;
use tracing_subscriber::{fmt, EnvFilter};

#[derive(Parser)]
#[command(
    name = "hhkb-studio-re-flasher",
    about = "HHKB Studio firmup toolkit (HID firmware update, Studio F7/F6 dialect)",
    version
)]
struct Cli {
    /// Increase log verbosity (-v debug, -vv trace). Or set RUST_LOG.
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List HID interfaces and whether the keyboard is in app or bootloader mode.
    Info,
    /// Parse a PFU container and print its six sections.
    Sections {
        /// PD-ID100_*.bin container.
        container: PathBuf,
    },
    /// Extract one section (MCU/MAIN, BT, TP1..TP4) from a PFU container to a file.
    Extract {
        container: PathBuf,
        out: PathBuf,
        /// Section name: MCU (or MAIN), BT, TP1, TP2, TP3, TP4.
        #[arg(long, default_value = "MCU")]
        section: String,
    },
    /// Unpack all six sections (mcu-stock.bin, bt.bin, tp1..4.cyacd) into a directory.
    Unpack {
        /// PD-ID100_*.bin container.
        container: PathBuf,
        /// Output directory (created if missing).
        out_dir: PathBuf,
    },
    /// Show the MCU reflash plan for an image. No device I/O.
    DryRun {
        /// Raw MCU image (e.g. out/hhkb-studio-re-prober.bin), or a container with --from-container.
        image: PathBuf,
        /// Treat `image` as a full PFU container and use its MCU section.
        #[arg(long)]
        from_container: bool,
    },
    /// Flash an MCU image over HID. Dry-run unless --execute is given.
    FlashMcu {
        image: PathBuf,
        #[arg(long)]
        from_container: bool,
        /// Actually write to the device. Without this it only prints the plan.
        #[arg(long)]
        execute: bool,
    },
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("read {}", path.display()))
}

fn mcu_image(container: &[u8]) -> Result<Vec<u8>> {
    Ok(container::mcu_section(container, &container::parse(container)?)?.to_vec())
}

fn load_image(path: &Path, from_container: bool) -> Result<Vec<u8>> {
    let raw = read(path)?;
    if from_container {
        mcu_image(&raw)
    } else {
        Ok(raw)
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let level = match cli.verbose {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("hhkb_studio_re_flasher={level},{level}")));
    fmt().with_env_filter(filter).with_target(false).init();

    match cli.cmd {
        Cmd::Info => flash::info()?,
        Cmd::Sections { container: c } => {
            for s in container::parse(&read(&c)?)? {
                println!(
                    "{:4} hdr={:<6} offset=0x{:06x} size=0x{:x} ({})",
                    s.name, s.header, s.offset, s.size, s.size
                );
            }
        }
        Cmd::Extract {
            container: c,
            out,
            section,
        } => {
            let raw = read(&c)?;
            let sections = container::parse(&raw)?;
            let data = container::section(&raw, &sections, &section)?;
            std::fs::write(&out, data).with_context(|| format!("write {}", out.display()))?;
            println!("wrote {} bytes ({}) to {}", data.len(), section, out.display());
        }
        Cmd::Unpack {
            container: c,
            out_dir,
        } => {
            let raw = read(&c)?;
            let sections = container::parse(&raw)?;
            std::fs::create_dir_all(&out_dir)
                .with_context(|| format!("mkdir {}", out_dir.display()))?;
            let files = [
                ("MCU", "mcu-stock.bin"),
                ("BT", "bt.bin"),
                ("TP1", "tp1.cyacd"),
                ("TP2", "tp2.cyacd"),
                ("TP3", "tp3.cyacd"),
                ("TP4", "tp4.cyacd"),
            ];
            for (name, filename) in files {
                let data = container::section(&raw, &sections, name)?;
                let dest = out_dir.join(filename);
                std::fs::write(&dest, data).with_context(|| format!("write {}", dest.display()))?;
                println!("{:4} -> {} ({} bytes)", name, dest.display(), data.len());
            }
        }
        Cmd::DryRun {
            image,
            from_container,
        } => {
            flash::dry_run(&protocol::plan_mcu(&load_image(&image, from_container)?));
        }
        Cmd::FlashMcu {
            image,
            from_container,
            execute,
        } => {
            let img = load_image(&image, from_container)?;
            flash::dry_run(&protocol::plan_mcu(&img));
            if !execute {
                println!("\n(dry run) add --execute to flash. This writes to the keyboard.");
                return Ok(());
            }
            warn!("--execute: writing to the keyboard now");
            flash::flash_mcu(&img)?;
        }
    }
    Ok(())
}
