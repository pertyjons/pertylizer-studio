//! Spectrogram rows over time.
use super::*;

/// Validated vertical row count for spectrogram heatmap rendering (`1..=1024`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct SpectrogramRows(usize);

impl SpectrogramRows {
    /// Minimum vertical row count.
    pub const MIN: usize = 1;
    /// Maximum vertical row count to bound heatmap grid allocation.
    pub const MAX: usize = 1024;
    /// Default balanced log-frequency spectrogram resolution (`64` rows).
    pub const DEFAULT: Self = Self(64);

    /// Construct a validated spectrogram row count within `1..=1024`.
    pub fn new(rows: usize) -> Result<Self, VizError> {
        if !(Self::MIN..=Self::MAX).contains(&rows) {
            return Err(VizError::OutOfRange {
                field: "vertical_rows",
                min: Self::MIN,
                max: Self::MAX,
            });
        }
        Ok(Self(rows))
    }

    /// Underlying row count.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl Default for SpectrogramRows {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Display options for [`build_spectrogram_scene`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SpectrogramViewSpec {
    pub freq_scale: LogFrequencyScale,
    /// Bounded number of vertical log-frequency rows emitted into the `Heatmap2D` grid.
    pub vertical_rows: SpectrogramRows,
}

impl Default for SpectrogramViewSpec {
    fn default() -> Self {
        Self {
            freq_scale: LogFrequencyScale::audio_default(),
            vertical_rows: SpectrogramRows::DEFAULT,
        }
    }
}

/// Build a 2D log-frequency spectrogram heatmap scene (`width = retained slices`, `height = rows`).
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn build_spectrogram_scene(
    analyzer: &SpectrogramAnalyzer,
    spec: &SpectrogramViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = "Spectrogram".to_owned();

    let cols = analyzer.retained_slices();
    let rows = spec.vertical_rows.as_usize();
    let bins = analyzer.bin_count();
    let cfg = analyzer.config();

    if cols > 0
        && bins > 1
        && let Some(cell_count) = cols.checked_mul(rows)
    {
        // Precompute the inclusive FFT bin span for each vertical log-frequency row
        // (top = max_hz, bottom = min_hz) so narrow-band tones between row centers are
        // preserved by max-pooling rather than dropped by nearest-bin sampling. Rows whose
        // band lies strictly above Nyquist carry `None` and remain at 0.0.
        let mut row_ranges: Vec<Option<(usize, usize)>> = Vec::with_capacity(rows);
        let nyquist = f64::from(cfg.sample_rate.as_u32()) * 0.5;
        let denom = rows.saturating_sub(1).max(1) as f32;
        for r in 0..rows {
            let norm_hi = if r == 0 {
                1.0
            } else {
                (1.0 - (r as f32 - 0.5) / denom).clamp(0.0, 1.0)
            };
            let norm_lo = if r + 1 >= rows {
                0.0
            } else {
                (1.0 - (r as f32 + 0.5) / denom).clamp(0.0, 1.0)
            };
            let hz_lo = spec.freq_scale.norm_to_hz(norm_lo);
            let hz_hi = spec.freq_scale.norm_to_hz(norm_hi);
            if hz_lo > nyquist {
                row_ranges.push(None);
            } else {
                let hz_hi_eff = hz_hi.min(nyquist);
                let bin_lo = ((hz_lo / nyquist) * (bins - 1) as f64)
                    .floor()
                    .clamp(0.0, (bins - 1) as f64) as usize;
                let bin_hi = ((hz_hi_eff / nyquist) * (bins - 1) as f64)
                    .ceil()
                    .clamp(0.0, (bins - 1) as f64) as usize;
                row_ranges.push(Some((bin_lo, bin_hi.max(bin_lo))));
            }
        }

        let mut values = vec![0.0_f32; cell_count];
        for c in 0..cols {
            if let Some(slice) = analyzer.slice(c) {
                for (r, &range_opt) in row_ranges.iter().enumerate() {
                    if let Some((bin_lo, bin_hi)) = range_opt {
                        let mut peak = 0.0_f32;
                        for &v in &slice.normalized[bin_lo..=bin_hi] {
                            if v > peak {
                                peak = v;
                            }
                        }
                        values[r * cols + c] = peak;
                    }
                }
            }
        }
        // Combine analyzer instance identity, reset epoch, slice count, analyzer geometry, and
        // view mapping into a deterministic 64-bit FNV-1a revision so renderers invalidate
        // cached textures on source switches, new slices, resets, or zoom/resolution changes.
        let mut rev: u64 = 0xcbf2_9ce4_8422_2325;
        for word in [
            analyzer.instance_id(),
            analyzer.reset_epoch(),
            analyzer.slices_written(),
            u64::from(cfg.sample_rate.as_u32()),
            cfg.fft_size.as_usize() as u64,
            rows as u64,
            spec.freq_scale.min_hz().to_bits(),
            spec.freq_scale.max_hz().to_bits(),
            u64::from(cfg.floor.as_f32().to_bits()),
            u64::from(cfg.ceiling_db.to_bits()),
        ] {
            for byte in word.to_le_bytes() {
                rev ^= u64::from(byte);
                rev = rev.wrapping_mul(0x0100_0000_01b3);
            }
        }
        scene.push(VizPrimitive::Heatmap2D {
            rect: VizRect::UNIT,
            width: cols,
            height: rows,
            revision: rev,
            values,
        });
    }

    // Frequency guide labels on left edge.
    for tick in spec.freq_scale.ticks() {
        if tick.major && !tick.label.is_empty() {
            let y = 1.0 - tick.norm;
            scene.push(VizPrimitive::GridLine {
                start: VizPoint::new(0.0, y),
                end: VizPoint::new(1.0, y),
                role: VizRole::GridMinor,
            });
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(0.01, (y - 0.01).clamp(0.04, 0.96)),
                text: tick.label,
                role: VizRole::AxisLabel,
                align: LabelAlign::Left,
            });
        }
    }
}
