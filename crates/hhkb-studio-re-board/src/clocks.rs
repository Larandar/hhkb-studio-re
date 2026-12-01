//! Clock tree with no external dependency.
//!
//! The board has a 12 MHz crystal (Y1), but an HSE that fails to start hangs
//! `embassy_stm32::init`, and a hang before USB is up is the one state that is
//! awkward to leave. So: MSI for the core, HSI48 trimmed from USB SOF for USB.
//! PH0/PH1 stay untouched. Move to HSE + PLL once the port is proven.

use embassy_stm32::Config;
use embassy_stm32::rcc::{Hsi48Config, MSIRange, Sysclk, mux};

pub fn config() -> Config {
    let mut config = Config::default();
    config.rcc.msi = Some(MSIRange::RANGE16M);
    config.rcc.sys = Sysclk::MSI;
    config.rcc.hsi48 = Some(Hsi48Config {
        sync_from_usb: true,
    });
    config.rcc.mux.clk48sel = mux::Clk48sel::HSI48;
    config
}
