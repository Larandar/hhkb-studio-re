//! Pure-Rust CapSense signal-processing pipeline:
//!   1. Baseline tracking & diff computation
//!   2. Active electrode mask & two-finger cluster detection
//!   3. Weighted centroid + raw / IIR / median-3 filtering + deadzone
//!   4. Output mapper (`Gesture`, `MidiCc`, `MidiPitchBend`, `MidiZones`, `RawDiffs`)
//!
//! No hardware MMIO calls here; unit-testable on the host.

use crate::config::{EzI2cRegs, FilterMode, IntPolicy, OutputMode, RuntimeConfig};
use crate::pads::MAX_ELECTRODES;

/// Scans discarded before the baselines are seeded (see `process_frame`).
const SEED_SKIP_FRAMES: u8 = 2;
/// Consecutive scans with an electrode well below its baseline before that
/// baseline is snapped down. A baseline can only be that high if it was
/// seeded with a finger on the pad.
const LOW_RESET_FRAMES: u8 = 8;
/// Consecutive untouched scans with an electrode between the noise and touch
/// thresholds before its baseline is snapped to the reading. Tracking is
/// frozen in that band, so without this an offset there would stay for good.
const MID_RESET_FRAMES: u16 = 200;

pub struct TouchPipeline {
    pub cfg: RuntimeConfig,
    n_electrodes: usize,
    initialized: bool,
    /// Scans still to discard before the baselines are seeded.
    warmup: u8,
    /// Consecutive scans counted towards [`LOW_RESET_FRAMES`].
    low_frames: u8,
    /// Consecutive scans counted towards [`MID_RESET_FRAMES`].
    mid_frames: u16,
    baselines: [u16; MAX_ELECTRODES],
    diffs: [i16; MAX_ELECTRODES],
    // Filter state (Q8 fixed-point centroid in 0..=4096<<8)
    med_hist: [i32; 3],
    med_idx: usize,
    iir_q8: i32,
    last_scaled: i16,
    last_touch: bool,
    last_cc: u8,
    last_zone_mask: u8,
    touch_down_pos: i16,
    dragging: bool,
    frame_seq: u8,
}

impl TouchPipeline {
    pub const fn new(n_electrodes: usize) -> Self {
        Self {
            cfg: RuntimeConfig::default_stock_compat(),
            n_electrodes,
            initialized: false,
            warmup: SEED_SKIP_FRAMES,
            low_frames: 0,
            mid_frames: 0,
            baselines: [0; MAX_ELECTRODES],
            diffs: [0; MAX_ELECTRODES],
            med_hist: [0; 3],
            med_idx: 0,
            iir_q8: 0,
            last_scaled: 0,
            last_touch: false,
            last_cc: 0xFF,
            last_zone_mask: 0,
            touch_down_pos: 0,
            dragging: false,
            frame_seq: 0,
        }
    }

    pub fn apply_config(&mut self, cfg: RuntimeConfig) {
        // A new scan resolution changes the count scale, so the old baselines
        // are meaningless: reseed them as for a forced recalibration.
        if (cfg.flags & RuntimeConfig::FLAG_FORCE_RECAL) != 0 || cfg.csd_bits != self.cfg.csd_bits {
            self.initialized = false;
            self.warmup = SEED_SKIP_FRAMES;
        }
        self.cfg = cfg;
    }

    /// Process one complete scan of raw CapSense counts and update `regs`.
    /// Returns `true` if `INT` should be pulsed according to `cfg.int_policy`.
    pub fn process_frame(&mut self, raw: &[u16], regs: &mut EzI2cRegs) -> bool {
        let n = self.n_electrodes.min(raw.len()).min(MAX_ELECTRODES);
        if n == 0 {
            return false;
        }

        if !self.initialized {
            // During the very first scan the electrodes not yet scanned still
            // float; from the second scan on they are driven low. A baseline
            // taken from the first scan would sit below every later reading
            // and could report a touch that never clears.
            if self.warmup > 0 {
                self.warmup -= 1;
                return false;
            }
            for i in 0..n {
                self.baselines[i] = raw[i];
                self.diffs[i] = 0;
            }
            self.initialized = true;
            return false;
        }

        let touch_th = self.cfg.touch_thresh as i32;
        let noise_th = self.cfg.noise_thresh as i32;

        let mut active_mask: u16 = 0;
        let mut active_count: u8 = 0;
        let mut sum_w: i32 = 0;
        let mut sum_pos: i32 = 0;
        let mut peak_diff: u16 = 0;

        for i in 0..n {
            let r = raw[i] as i32;
            let b = self.baselines[i] as i32;
            let d = r - b;

            // Slow baseline tracking when below noise threshold (or negative drift).
            if d < noise_th {
                let adj = if d > 0 { 1 } else if d < 0 { -1 } else { 0 };
                self.baselines[i] = (b + adj).clamp(0, u16::MAX as i32) as u16;
            }

            let clamped_d = d.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            self.diffs[i] = clamped_d;

            if d >= touch_th {
                active_mask |= 1u16 << i;
                active_count = active_count.saturating_add(1);
                sum_w += d;
                sum_pos += d * (i as i32);
                if (d as u16) > peak_diff {
                    peak_diff = d as u16;
                }
            }
        }

        let touched = active_count > 0 && sum_w > 0;

        // Baseline recovery. Slow tracking moves one count per scan and stops
        // between the two thresholds, so two cases get a snap instead.
        let low = (0..n).any(|i| (self.diffs[i] as i32) <= -noise_th);
        let mid = (0..n).any(|i| (noise_th..touch_th).contains(&(self.diffs[i] as i32)));
        self.low_frames = if low { self.low_frames.saturating_add(1) } else { 0 };
        self.mid_frames = if mid && !touched { self.mid_frames.saturating_add(1) } else { 0 };
        if self.low_frames >= LOW_RESET_FRAMES {
            for i in 0..n {
                if (self.diffs[i] as i32) <= -noise_th {
                    self.baselines[i] = raw[i];
                    self.diffs[i] = 0;
                }
            }
            self.low_frames = 0;
        }
        if self.mid_frames >= MID_RESET_FRAMES {
            for i in 0..n {
                if (noise_th..touch_th).contains(&(self.diffs[i] as i32)) {
                    self.baselines[i] = raw[i];
                    self.diffs[i] = 0;
                }
            }
            self.mid_frames = 0;
        }
        // Normalized 0..=4096 position across electrodes 0..(n-1).
        let norm_pos: i32 = if touched && n > 1 {
            let mut p = (sum_pos * 4096) / (sum_w * ((n - 1) as i32));
            p = p.clamp(0, 4096);
            if (self.cfg.flags & RuntimeConfig::FLAG_INVERT_AXIS) != 0 {
                p = 4096 - p;
            }
            p
        } else {
            0
        };

        // Filter stage
        let filtered_norm: i32 = if !touched {
            self.med_hist = [0; 3];
            self.iir_q8 = 0;
            0
        } else {
            let pre = match self.cfg.filter_mode {
                FilterMode::RawBypass | FilterMode::Iir => norm_pos,
                FilterMode::Median3Iir => {
                    if !self.last_touch {
                        // First touch: seed the whole window so the median is not
                        // dragged toward the zeroed history.
                        self.med_hist = [norm_pos; 3];
                        self.med_idx = 0;
                    } else {
                        self.med_hist[self.med_idx] = norm_pos;
                        self.med_idx = (self.med_idx + 1) % 3;
                    }
                    median3(self.med_hist[0], self.med_hist[1], self.med_hist[2])
                }
            };
            match self.cfg.filter_mode {
                FilterMode::RawBypass => pre,
                FilterMode::Iir | FilterMode::Median3Iir => {
                    if !self.last_touch {
                        self.iir_q8 = pre << 8;
                    } else {
                        let alpha = self.cfg.iir_alpha as i32;
                        let target_q8 = pre << 8;
                        self.iir_q8 += ((target_q8 - self.iir_q8) * alpha) >> 8;
                    }
                    self.iir_q8 >> 8
                }
            }
        };

        // Stock-compatible scaling: pos * scale / 4096
        // The scale register is host-writable; keep the result inside `i16`.
        let scale = (regs.scale() as i32).min(i16::MAX as i32);
        let raw_scaled =
            ((filtered_norm * scale) / 4096).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let scaled = if touched && self.last_touch {
            let diff = (raw_scaled as i32 - self.last_scaled as i32).unsigned_abs();
            if diff < self.cfg.deadzone as u32 {
                self.last_scaled
            } else {
                raw_scaled
            }
        } else {
            raw_scaled
        };

        // Update stock-compatible live registers (0x11..0x16). Reg 0x19 stays 0x00 as
        // on stock: the host's frame check treats any other value as a truncated read.
        self.frame_seq = self.frame_seq.wrapping_add(1);
        regs.buf[0x11] = if touched { 0x01 } else { 0x00 };
        regs.buf[0x12] = active_count;
        let mask_le = active_mask.to_le_bytes();
        regs.buf[0x13] = mask_le[0];
        regs.buf[0x14] = mask_le[1];
        let pos_le = scaled.to_le_bytes();
        regs.buf[0x15] = pos_le[0];
        regs.buf[0x16] = pos_le[1];
        // Frame counter, in the last byte of the extended block.
        regs.buf[0x3F] = self.frame_seq;

        // Gesture / event state machine (0x17..0x1D)
        let mut changed = false;
        let delta = scaled.wrapping_sub(self.last_scaled);
        if touched && !self.last_touch {
            self.touch_down_pos = scaled;
            self.dragging = false;
            write_event(regs, 0x09, 0, scaled, 0); // touch down
            changed = true;
        } else if touched && self.last_touch {
            if delta != 0 {
                let evt = if !self.dragging {
                    self.dragging = true;
                    0x05 // swipe start
                } else {
                    0x06 // drag / move
                };
                let dir = regs.dir_base().wrapping_add(if delta <= 0 { 1 } else { 2 });
                write_event(regs, evt, dir, scaled, delta);
                changed = true;
            }
        } else if !touched && self.last_touch {
            let evt = if self.dragging { 0x07 } else { 0x0B }; // release vs tap
            write_event(regs, evt, 0, self.last_scaled, 0);
            self.dragging = false;
            changed = true;
        }

        // Extended output payload (0x30..0x3F)
        let pressure = sum_w.clamp(0, u16::MAX as i32) as u16;
        match self.cfg.output_mode {
            OutputMode::Gesture => {
                regs.buf[0x30..0x32].copy_from_slice(&scaled.to_le_bytes());
                regs.buf[0x32..0x34].copy_from_slice(&delta.to_le_bytes());
                regs.buf[0x34..0x36].copy_from_slice(&peak_diff.to_le_bytes());
            }
            OutputMode::MidiCc => {
                let cc = if touched {
                    ((filtered_norm * 127) / 4096).clamp(0, 127) as u8
                } else if self.last_cc > 127 {
                    // No touch yet (`last_cc` still holds its sentinel).
                    0
                } else {
                    self.last_cc
                };
                let cc_changed = touched && cc != self.last_cc;
                if cc_changed {
                    self.last_cc = cc;
                    changed = true;
                }
                let clusters = count_disjoint_clusters(active_mask);
                regs.buf[0x30] = cc;
                regs.buf[0x31] = if cc_changed { 1 } else { 0 };
                regs.buf[0x32..0x34].copy_from_slice(&pressure.to_le_bytes());
                regs.buf[0x34] = 0; // reserved for 2nd finger centroid
                regs.buf[0x35] = clusters;
            }
            OutputMode::MidiPitchBend => {
                let bend: u16 = if touched {
                    ((filtered_norm * 16383) / 4096).clamp(0, 16383) as u16
                } else {
                    8192 // center
                };
                regs.buf[0x30..0x32].copy_from_slice(&bend.to_le_bytes());
                regs.buf[0x32..0x34].copy_from_slice(&pressure.to_le_bytes());
                regs.buf[0x34..0x36].copy_from_slice(&delta.to_le_bytes());
                if touched || self.last_touch {
                    changed = true;
                }
            }
            OutputMode::MidiZones => {
                let zc = self.cfg.zone_count.clamp(2, 8) as usize;
                let mut zmask: u8 = 0;
                let mut zvel = [0u8; 8];
                let mut active_zone: u8 = 0xFF;
                for i in 0..n {
                    if (active_mask & (1u16 << i)) != 0 {
                        let z = (i * zc) / n;
                        let z = z.min(zc - 1);
                        zmask |= 1u8 << z;
                        let vel = ((self.diffs[i] as i32) * 127 / 256).clamp(1, 127) as u8;
                        if vel > zvel[z] {
                            zvel[z] = vel;
                        }
                        if active_zone == 0xFF {
                            active_zone = z as u8;
                        }
                    }
                }
                let rising = zmask & !self.last_zone_mask;
                let falling = !zmask & self.last_zone_mask;
                if rising != 0 || falling != 0 {
                    changed = true;
                }
                self.last_zone_mask = zmask;
                regs.buf[0x30] = zmask;
                regs.buf[0x31] = rising;
                regs.buf[0x32] = falling;
                regs.buf[0x33] = active_zone;
                regs.buf[0x34..0x3C].copy_from_slice(&zvel);
            }
            OutputMode::RawDiffs => {
                let base = (self.cfg.raw_page as usize) * 7;
                // Seven diffs per page: 0x3E is left free and 0x3F holds the frame counter.
                for slot in 0..7 {
                    let idx = base + slot;
                    let d = if idx < n { self.diffs[idx] } else { 0 };
                    let off = 0x30 + slot * 2;
                    regs.buf[off..off + 2].copy_from_slice(&d.to_le_bytes());
                }
                changed = true;
            }
        }

        self.last_touch = touched;
        self.last_scaled = scaled;

        match self.cfg.int_policy {
            IntPolicy::OnChange => changed,
            IntPolicy::EveryFrame => true,
            IntPolicy::Suppress => false,
        }
    }
}

fn write_event(regs: &mut EzI2cRegs, evt: u8, dir: u8, pos: i16, delta: i16) {
    regs.buf[0x17] = evt;
    regs.buf[0x18] = dir;
    regs.buf[0x1A..0x1C].copy_from_slice(&pos.to_le_bytes());
    regs.buf[0x1C..0x1E].copy_from_slice(&delta.to_le_bytes());
}

fn median3(a: i32, b: i32, c: i32) -> i32 {
    if (a >= b && a <= c) || (a <= b && a >= c) {
        a
    } else if (b >= a && b <= c) || (b <= a && b >= c) {
        b
    } else {
        c
    }
}

/// Count disjoint contiguous bit runs in `mask` (exposes 2-finger touches).
pub fn count_disjoint_clusters(mask: u16) -> u8 {
    let mut count = 0u8;
    let mut in_run = false;
    for bit in 0..16 {
        let on = (mask & (1u16 << bit)) != 0;
        if on && !in_run {
            count += 1;
            in_run = true;
        } else if !on {
            in_run = false;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BOOTLOADER_MAGIC, REG_BOOTLOADER_CMD};

    #[test]
    fn bootloader_magic_sets_flag() {
        let mut regs = EzI2cRegs::new(0x42, 0x0100, 0x18);
        regs.reg_ptr = REG_BOOTLOADER_CMD as u8;
        regs.write_byte(BOOTLOADER_MAGIC);
        assert!(regs.bootloader_requested);
    }

    #[test]
    fn runtime_config_atomic_commit() {
        let mut regs = EzI2cRegs::new(0x42, 0x0100, 0x18);
        let mut cfg = RuntimeConfig::default_stock_compat();
        cfg.output_mode = OutputMode::MidiCc;
        cfg.active_hz = 100;
        cfg.csd_bits = 10;
        cfg.commit_seq = 1;

        regs.reg_ptr = 0x20;
        for b in cfg.to_wire() {
            regs.write_byte(b);
        }
        let latched = regs.take_committed_config().expect("should commit");
        assert_eq!(latched.output_mode, OutputMode::MidiCc);
        assert_eq!(latched.active_hz, 100);
        assert_eq!(latched.csd_bits, 10);
        assert!(regs.take_committed_config().is_none());
    }

    #[test]
    fn two_finger_cluster_detection() {
        assert_eq!(count_disjoint_clusters(0x0000), 0);
        assert_eq!(count_disjoint_clusters(0x000E), 1);
        assert_eq!(count_disjoint_clusters(0x0186), 2); // hardware capture example
    }

    #[test]
    fn midi_cc_and_zones_pipeline() {
        let mut regs = EzI2cRegs::new(0x42, 0x0100, 0x18);
        let mut pipe = TouchPipeline::new(12);
        let base = [1000u16; 12];
        // Prime baselines
        // The warm-up scans are discarded; the next one seeds the baselines.
        for _ in 0..=SEED_SKIP_FRAMES {
            pipe.process_frame(&base, &mut regs);
        }

        // Switch to MIDI_CC raw bypass
        let mut cfg = RuntimeConfig::default_stock_compat();
        cfg.output_mode = OutputMode::MidiCc;
        cfg.filter_mode = FilterMode::RawBypass;
        pipe.apply_config(cfg);

        // Touch electrode 11 (far end) -> CC should be 127
        let mut touch = base;
        touch[11] = 1100;
        assert!(pipe.process_frame(&touch, &mut regs));
        assert_eq!(regs.buf[0x11], 0x01);
        assert_eq!(regs.buf[0x30], 127);

        // Switch to MIDI_ZONES (4 zones) and touch electrode 0 + 11 simultaneously
        cfg.output_mode = OutputMode::MidiZones;
        cfg.zone_count = 4;
        pipe.apply_config(cfg);
        touch[0] = 1080;
        assert!(pipe.process_frame(&touch, &mut regs));
        assert_eq!(regs.buf[0x30], 0b1001); // zone 0 and zone 3 active
    }

    #[test]
    fn median3_first_touch_reports_position() {
        let mut regs = EzI2cRegs::new(0x42, 0x0100, 0x18);
        let mut pipe = TouchPipeline::new(12);
        let base = [1000u16; 12];
        // Prime baselines
        // The warm-up scans are discarded; the next one seeds the baselines.
        for _ in 0..=SEED_SKIP_FRAMES {
            pipe.process_frame(&base, &mut regs);
        }

        let mut cfg = RuntimeConfig::default_stock_compat();
        cfg.filter_mode = FilterMode::Median3Iir;
        pipe.apply_config(cfg);

        // Touch electrode 11 (far end) -> full-scale position = scale (64)
        let mut touch = base;
        touch[11] = 1100;
        pipe.process_frame(&touch, &mut regs);
        assert_eq!(i16::from_le_bytes([regs.buf[0x15], regs.buf[0x16]]), 64);
        assert_eq!(regs.buf[0x17], 0x09); // touch down

        // Same frame again: position must stay at 64
        pipe.process_frame(&touch, &mut regs);
        assert_eq!(i16::from_le_bytes([regs.buf[0x15], regs.buf[0x16]]), 64);
    }
    #[test]
    fn baseline_seeded_under_a_finger_recovers() {
        let mut regs = EzI2cRegs::new(0x22, 0x23, 0x0009);
        let mut pipe = TouchPipeline::new(12);
        // Seeded with a finger on electrode 5.
        let mut pressed = [1000u16; 12];
        pressed[5] = 1200;
        for _ in 0..=SEED_SKIP_FRAMES {
            pipe.process_frame(&pressed, &mut regs);
        }
        // Finger lifts: the electrode reads far below its baseline until the snap.
        let idle = [1000u16; 12];
        for _ in 0..LOW_RESET_FRAMES {
            pipe.process_frame(&idle, &mut regs);
        }
        // A touch right after is seen at full strength.
        pipe.process_frame(&pressed, &mut regs);
        assert_eq!(regs.buf[0x11] & 1, 1);
    }
}
