//! Bare-metal PSoC 4000 `SCB0` (`0x4006_0000`) I2C Slave / EZI2C driver.
//!
//! Hardware notes:
//! - `SCB0` base `0x4006_0000` and IRQ 5 are verified from `out/tp4.cyacd`.
//! - HSIOM/GPIO pin setup for SCL/SDA is done by the caller (`main.rs`).
//!   The exact SCL/SDA pin pair still needs checking against the pin init (note `P1.3` is an electrode).

use crate::config::EzI2cRegs;
use crate::regs::{cm0, gpio, read_vol, scb0, write_vol};

// SCB0_CTRL bits (PSoC 4000 TRM)
const CTRL_EC_AM_MODE: u32 = 1 << 8; // Externally clocked address match (works in deep sleep)
const CTRL_ENABLED: u32 = 1 << 31;

// SCB0_I2C_CTRL bits
const I2C_CTRL_S_GENERAL_IGNORE: u32 = 1 << 11;
const I2C_CTRL_S_READY_DATA_ACK: u32 = 1 << 13;
const I2C_CTRL_S_NOT_READY_DATA_NACK: u32 = 1 << 15;
const I2C_CTRL_SLAVE_MODE: u32 = 1 << 30;

// SCB0_I2C_S_CMD bits
const I2C_S_CMD_S_ACK: u32 = 1 << 0;

// SCB0_INTR_S bits (PSoC 4000 TRM)
const INTR_S_I2C_ARB_LOST: u32 = 1 << 0;
const INTR_S_I2C_STOP: u32 = 1 << 4;
const INTR_S_I2C_ADDR_MATCH: u32 = 1 << 6;
const INTR_S_I2C_BUS_ERROR: u32 = 1 << 8;

// SCB0_INTR_RX bits
const INTR_RX_NOT_EMPTY: u32 = 1 << 2;

// SCB0_I2C_STATUS bits
const I2C_STATUS_S_READ: u32 = 1 << 4;

// SCB0 TX FIFO depth (entries)
const TX_FIFO_DEPTH: u32 = 8;

// INT line to the host: P3.2, active low, held low until the master reads.
const INT_PIN_BIT: u32 = 1 << 2;
const INT_PORT: u8 = 3;

/// Tracks EZI2C transaction phase (first RX byte after address match = register offset).
pub struct Scb0State {
    expecting_reg_ptr: bool,
    busy: bool,
}

impl Scb0State {
    pub const fn new() -> Self {
        Self {
            expecting_reg_ptr: true,
            busy: false,
        }
    }

    /// True between an address match and the matching STOP/error.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Initialize `SCB0` as an I2C slave with 7-bit address `addr_7bit` (read from `0x127F`).
    ///
    /// # Safety
    /// Writes directly to `SCB0` MMIO registers.
    pub unsafe fn init(&mut self, addr_7bit: u8) {
        self.expecting_reg_ptr = true;
        self.busy = false;

        // Keep SCB0 disabled (CTRL.ENABLED clear) while configuring, EC address match mode as stock.
        write_vol(scb0::CTRL, CTRL_EC_AM_MODE);

        // Stock writes 0x4000_0800 (SLAVE_MODE | S_GENERAL_IGNORE) and ACKs data by hand.
        // Deliberate simplification: hardware data ACK/NACK is used here. Unverified until
        // hardware test CT-C6. Address ACK stays manual via I2C_S_CMD (see on_irq).
        write_vol(
            scb0::I2C_CTRL,
            I2C_CTRL_SLAVE_MODE
                | I2C_CTRL_S_GENERAL_IGNORE
                | I2C_CTRL_S_READY_DATA_ACK
                | I2C_CTRL_S_NOT_READY_DATA_NACK,
        );

        // RX_MATCH: bits [23:16] = address mask (0xFE), bits [7:0] = 8-bit address (7-bit << 1).
        let addr_8bit = ((addr_7bit & 0x7F) as u32) << 1;
        write_vol(scb0::RX_MATCH, (0xFEu32 << 16) | addr_8bit);

        // 8-bit MSB-first data frames, clear FIFOs
        write_vol(scb0::RX_CTRL, 0x8000_0107);
        write_vol(scb0::TX_CTRL, 0x8000_0107);
        write_vol(scb0::RX_FIFO_CTRL, 0);
        write_vol(scb0::TX_FIFO_CTRL, 0);

        // Interrupt masks. Stock leaves INTR_I2C_EC_MASK at 0, so an address match does
        // not wake a sleeping pad: it stretches SCL until the next WDT tick. We follow
        // stock; `MIN_SLEEP_HZ` keeps that stretch under the hosts' limits.
        write_vol(scb0::INTR_I2C_EC_MASK, 0);
        write_vol(scb0::INTR_M_MASK, 0);
        write_vol(scb0::INTR_TX_MASK, 0);
        write_vol(scb0::INTR_RX_MASK, INTR_RX_NOT_EMPTY);
        write_vol(
            scb0::INTR_S_MASK,
            INTR_S_I2C_ARB_LOST | INTR_S_I2C_STOP | INTR_S_I2C_ADDR_MATCH | INTR_S_I2C_BUS_ERROR,
        );

        // Clear pending interrupts
        write_vol(scb0::INTR_S, 0xFFFF_FFFF);
        write_vol(scb0::INTR_RX, 0xFFFF_FFFF);
        write_vol(scb0::INTR_TX, 0xFFFF_FFFF);
        write_vol(scb0::INTR_I2C_EC, 0xFFFF_FFFF);

        // Enable SCB0 IRQ in NVIC (write-1-to-set; zero bits are no-ops)
        write_vol(cm0::NVIC_ISER, 1 << cm0::IRQ_SCB0);

        // Enable SCB0, keeping the stock mode bits
        write_vol(scb0::CTRL, read_vol(scb0::CTRL) | CTRL_ENABLED);
    }

    /// Service `SCB0` IRQ 5.
    ///
    /// Order: EC status, RX drain, STOP/bus error/arbitration loss, ADDR_MATCH, TX refill.
    ///
    /// # Safety
    /// Accesses `SCB0` MMIO registers; call only from `SCB0` ISR with interrupts masked.
    pub unsafe fn on_irq(&mut self, regs: &mut EzI2cRegs) {
        // 1. EC status: write back non-zero value to clear.
        let ec = read_vol(scb0::INTR_I2C_EC);
        if ec != 0 {
            write_vol(scb0::INTR_I2C_EC, ec);
        }

        // 2. Drain RX FIFO: first byte after address is the register pointer, the rest are data.
        while (read_vol(scb0::RX_FIFO_STATUS) & 0x0F) != 0 {
            let byte = (read_vol(scb0::RX_FIFO_RD) & 0xFF) as u8;
            if self.expecting_reg_ptr {
                regs.reg_ptr = byte;
                self.expecting_reg_ptr = false;
            } else {
                regs.write_byte(byte);
            }
        }
        write_vol(scb0::INTR_RX, INTR_RX_NOT_EMPTY);

        // 3. STOP / bus error / arbitration loss end the transaction. Handled before ADDR_MATCH
        //    so a pending STOP from the previous transaction cannot wipe a new read's prefill.
        let intr_s = read_vol(scb0::INTR_S);
        let end_bits = intr_s & (INTR_S_I2C_STOP | INTR_S_I2C_BUS_ERROR | INTR_S_I2C_ARB_LOST);
        if end_bits != 0 {
            write_vol(scb0::INTR_TX_MASK, 0);
            clear_tx_fifo();
            self.expecting_reg_ptr = true;
            self.busy = false;
            int_release();
            write_vol(scb0::INTR_S, end_bits);
        }

        // 4. Address match: prefill TX for a read, or expect a register pointer for a write.
        if (intr_s & INTR_S_I2C_ADDR_MATCH) != 0 {
            self.busy = true;
            if (read_vol(scb0::I2C_STATUS) & I2C_STATUS_S_READ) != 0 {
                clear_tx_fifo();
                regs.begin_read();
                fill_tx_fifo(regs);
                write_vol(scb0::INTR_TX, scb0::INTR_TX_EMPTY);
                write_vol(scb0::INTR_TX_MASK, scb0::INTR_TX_EMPTY);
            } else {
                self.expecting_reg_ptr = true;
            }
            write_vol(scb0::INTR_S, INTR_S_I2C_ADDR_MATCH);
            write_vol(scb0::I2C_S_CMD, I2C_S_CMD_S_ACK);
        }

        // 5. TX FIFO refill request.
        if (read_vol(scb0::INTR_CAUSE) & scb0::INTR_CAUSE_TX) != 0 {
            fill_tx_fifo(regs);
            write_vol(scb0::INTR_TX, scb0::INTR_TX_EMPTY);
        }
    }
}

/// Drive the INT line low (P3.2), signalling the host that data is ready.
///
/// # Safety
/// Writes the GPIO port 3 data register.
pub unsafe fn int_assert() {
    let dr = gpio::prt_dr(INT_PORT);
    write_vol(dr, read_vol(dr) & !INT_PIN_BIT);
}

/// Release the INT line (P3.2 high).
///
/// # Safety
/// Writes the GPIO port 3 data register.
pub unsafe fn int_release() {
    let dr = gpio::prt_dr(INT_PORT);
    write_vol(dr, read_vol(dr) | INT_PIN_BIT);
}

/// Clear the TX FIFO by pulsing `TX_FIFO_CTRL.CLEAR`.
unsafe fn clear_tx_fifo() {
    write_vol(scb0::TX_FIFO_CTRL, scb0::TX_FIFO_CLEAR);
    write_vol(scb0::TX_FIFO_CTRL, 0);
}

/// Top up the TX FIFO to `TX_FIFO_DEPTH` entries from the register bank.
unsafe fn fill_tx_fifo(regs: &mut EzI2cRegs) {
    for _ in 0..TX_FIFO_DEPTH {
        if (read_vol(scb0::TX_FIFO_STATUS) & 0x0F) >= TX_FIFO_DEPTH {
            break;
        }
        write_vol(scb0::TX_FIFO_WR, regs.next_tx_byte() as u32);
    }
}
