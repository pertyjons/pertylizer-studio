//! Loudness blocks and their histogram.
use super::*;

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn lufs_histogram_bin(block_lufs: f64) -> usize {
    let clamped = block_lufs.clamp(ABSOLUTE_GATE_LUFS, LUFS_HISTOGRAM_MAX);
    let idx = ((clamped - ABSOLUTE_GATE_LUFS) / LUFS_HISTOGRAM_STEP).floor() as usize;
    idx.min(LUFS_HISTOGRAM_BINS - 1)
}

fn energy_to_lufs(mean_square: f64, floor: DecibelFloor) -> f32 {
    if !mean_square.is_finite() || mean_square <= 0.0 {
        return floor.as_f32();
    }
    let lufs = LUFS_OFFSET + 10.0 * mean_square.log10();
    if !lufs.is_finite() {
        floor.as_f32()
    } else {
        (lufs as f32).max(floor.as_f32())
    }
}

impl LevelMeterAnalyzer {
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn finalize_block(&mut self) {
        let floor = self.config.floor;

        let mut peak_db = [floor.as_f32(); 2];
        let mut peak_hold_db = [floor.as_f32(); 2];
        let mut rms_db = [floor.as_f32(); 2];
        let mut true_peak_db = [floor.as_f32(); 2];

        for ch in 0..2 {
            peak_db[ch] = linear_to_db(self.block_peak[ch], floor);
            peak_hold_db[ch] = linear_to_db(self.peak_hold_linear[ch], floor);
            true_peak_db[ch] = linear_to_db(self.block_true_peak[ch], floor);

            let rms = if self.rms_filled > 0 {
                (self.rms_sum[ch] / self.rms_filled as f64).sqrt() as f32
            } else {
                0.0
            };
            rms_db[ch] = linear_to_db(rms, floor);
        }

        // Momentary (400 ms = 4 hops).
        let momentary_lufs = if self.lufs_blocks_seen >= 4 {
            let mut sum = 0.0_f64;
            for back in 1..=4 {
                let idx = (self.lufs_block_pos + 30 - back) % 30;
                sum += self.lufs_blocks_3s[idx];
            }
            energy_to_lufs(sum * 0.25, floor)
        } else {
            floor.as_f32()
        };

        // Short-term (3.0 s = 30 hops).
        let short_term_lufs = if self.lufs_blocks_seen >= 30 {
            let sum: f64 = self.lufs_blocks_3s.iter().sum();
            energy_to_lufs(sum / 30.0, floor)
        } else if self.lufs_blocks_seen >= 4 {
            let count = self.lufs_blocks_seen.min(30);
            let mut sum = 0.0_f64;
            for back in 1..=count {
                let idx = (self.lufs_block_pos + 30 - back) % 30;
                sum += self.lufs_blocks_3s[idx];
            }
            energy_to_lufs(sum / count as f64, floor)
        } else {
            floor.as_f32()
        };

        // Integrated loudness: BS.1770-4 relative gate (-10 LU below ungated mean of blocks > -70 LKFS)
        // evaluated in O(LUFS_HISTOGRAM_BINS) constant time over unbounded session duration.
        let integrated_lufs = if self.gated_total_count == 0 {
            floor.as_f32()
        } else {
            let ungated_mean = self.gated_total_energy / self.gated_total_count as f64;
            let rel_threshold_energy = ungated_mean * 0.1; // -10 LU == factor of 0.1 in energy.
            let mut rel_sum = 0.0_f64;
            let mut rel_count = 0u64;
            for bin in 0..LUFS_HISTOGRAM_BINS {
                let count = self.gated_bin_counts[bin];
                if count == 0 {
                    continue;
                }
                let bin_mean = self.gated_bin_energies[bin] / count as f64;
                if bin_mean > rel_threshold_energy {
                    rel_sum += self.gated_bin_energies[bin];
                    rel_count = rel_count.saturating_add(count);
                }
            }
            if rel_count > 0 {
                energy_to_lufs(rel_sum / rel_count as f64, floor)
            } else {
                floor.as_f32()
            }
        };

        self.reading = LevelReading {
            peak_linear: self.block_peak,
            peak_db,
            peak_hold_db,
            rms_db,
            true_peak_db,
            momentary_lufs,
            short_term_lufs,
            integrated_lufs,
            clipped: self.clipped,
            clip_count: self.clip_count,
        };
    }
}
