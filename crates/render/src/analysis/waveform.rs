//! Multi-resolution min/max/RMS waveform mipmap for exact boundary queries and O(pixels) zooming.

use super::{AnalysisError, clean_sample};

/// Min, max, and RMS amplitude summary for one contiguous frame bucket.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[must_use]
pub struct WaveformBucket {
    pub min: f32,
    pub max: f32,
    pub rms: f32,
}

#[derive(Debug, Clone, Copy, Default)]
struct MipBucket {
    min: f32,
    max: f32,
    sum_sq: f64,
    frames: usize,
}

impl MipBucket {
    fn merge(a: Self, b: Self) -> Self {
        Self {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
            sum_sq: a.sum_sq + b.sum_sq,
            frames: a.frames.saturating_add(b.frames),
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn to_waveform_bucket(self) -> WaveformBucket {
        if self.frames == 0 {
            return WaveformBucket::default();
        }
        WaveformBucket {
            min: self.min,
            max: self.max,
            rms: (self.sum_sq / self.frames as f64).sqrt() as f32,
        }
    }
}

/// Fixed-resolution waveform summary across one channel.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct WaveformOverview {
    pub total_frames: usize,
    pub frames_per_bucket: usize,
    pub buckets: Vec<WaveformBucket>,
}

impl WaveformOverview {
    /// Build a single-level overview over mono samples with `frames_per_bucket` frames per entry.
    #[allow(clippy::cast_precision_loss)]
    pub fn build_mono(samples: &[f32], frames_per_bucket: usize) -> Result<Self, AnalysisError> {
        if frames_per_bucket == 0 {
            return Err(AnalysisError::InvalidSize {
                field: "frames_per_bucket",
            });
        }
        let mut buckets = Vec::with_capacity(samples.len().div_ceil(frames_per_bucket));
        for chunk in samples.chunks(frames_per_bucket) {
            let mut min = f32::INFINITY;
            let mut max = f32::NEG_INFINITY;
            let mut sum_sq = 0.0_f64;
            for &raw in chunk {
                let s = clean_sample(raw);
                if s < min {
                    min = s;
                }
                if s > max {
                    max = s;
                }
                sum_sq += f64::from(s) * f64::from(s);
            }
            if !min.is_finite() {
                min = 0.0;
                max = 0.0;
            }
            let rms = (sum_sq / chunk.len() as f64).sqrt() as f32;
            buckets.push(WaveformBucket { min, max, rms });
        }
        Ok(Self {
            total_frames: samples.len(),
            frames_per_bucket,
            buckets,
        })
    }
}

#[derive(Debug, Clone)]
struct MipLevel {
    frames_per_bucket: usize,
    buckets: Vec<MipBucket>,
}

/// Power-of-two hierarchical waveform mipmap supporting exact-boundary, frame-weighted RMS
/// range queries at arbitrary zoom levels over mono or interleaved stereo audio.
#[derive(Debug, Clone)]
#[must_use]
pub struct WaveformMipmap {
    total_frames: usize,
    channels: usize,
    /// Sanitized per-channel fine samples for exact partial-boundary and high-zoom queries.
    fine_samples: Vec<Vec<f32>>,
    /// Per-channel pyramid: level 0 has `BASE_BUCKET_FRAMES`, level `k` has `BASE * 2^k`.
    levels: Vec<Vec<MipLevel>>,
}

const BASE_BUCKET_FRAMES: usize = 16;

impl WaveformMipmap {
    /// Build a multi-resolution mipmap from mono (`channels = 1`) or interleaved stereo
    /// (`channels = 2`) PCM samples.
    pub fn build(samples: &[f32], channels: usize) -> Result<Self, AnalysisError> {
        if channels == 0 || channels > 2 {
            return Err(AnalysisError::InvalidSize { field: "channels" });
        }
        let total_frames = samples.len() / channels;
        let mut fine_samples = Vec::with_capacity(channels);
        let mut per_channel = Vec::with_capacity(channels);

        for ch in 0..channels {
            let mut fine = Vec::with_capacity(total_frames);
            for f in 0..total_frames {
                fine.push(clean_sample(samples[f * channels + ch]));
            }

            let mut base_buckets = Vec::with_capacity(total_frames.div_ceil(BASE_BUCKET_FRAMES));
            let mut frame = 0usize;
            while frame < total_frames {
                let end = (frame + BASE_BUCKET_FRAMES).min(total_frames);
                let mut min = f32::INFINITY;
                let mut max = f32::NEG_INFINITY;
                let mut sum_sq = 0.0_f64;
                for &s in &fine[frame..end] {
                    if s < min {
                        min = s;
                    }
                    if s > max {
                        max = s;
                    }
                    sum_sq += f64::from(s) * f64::from(s);
                }
                base_buckets.push(MipBucket {
                    min: if min.is_finite() { min } else { 0.0 },
                    max: if max.is_finite() { max } else { 0.0 },
                    sum_sq,
                    frames: end - frame,
                });
                frame = end;
            }

            let mut pyramid = Vec::new();
            let mut stride = BASE_BUCKET_FRAMES;
            let mut cur = base_buckets;
            loop {
                let len = cur.len();
                pyramid.push(MipLevel {
                    frames_per_bucket: stride,
                    buckets: cur,
                });
                if len <= 1 {
                    break;
                }
                let prev = &pyramid[pyramid.len() - 1].buckets;
                let mut next = Vec::with_capacity(len.div_ceil(2));
                let mut i = 0;
                while i < len {
                    if i + 1 < len {
                        next.push(MipBucket::merge(prev[i], prev[i + 1]));
                    } else {
                        next.push(prev[i]);
                    }
                    i += 2;
                }
                stride = stride.saturating_mul(2);
                cur = next;
            }
            fine_samples.push(fine);
            per_channel.push(pyramid);
        }

        Ok(Self {
            total_frames,
            channels,
            fine_samples,
            levels: per_channel,
        })
    }

    /// Total frames represented by this mipmap.
    #[must_use]
    pub const fn total_frames(&self) -> usize {
        self.total_frames
    }

    /// Number of channels (`1` or `2`).
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// Number of pyramid levels per channel.
    #[must_use]
    pub fn level_count(&self) -> usize {
        self.levels.first().map_or(0, Vec::len)
    }

    /// Query exact `[start_frame, end_frame)` of `channel` resampled into `target_buckets` buckets.
    ///
    /// Aggregates only fully covered mip buckets and evaluates partial head/tail boundaries
    /// directly from fine samples, so samples outside `[start_frame, end_frame)` never leak in
    /// and RMS is weighted by exact frame counts.
    pub fn query_range(
        &self,
        channel: usize,
        start_frame: usize,
        end_frame: usize,
        target_buckets: usize,
        out: &mut Vec<WaveformBucket>,
    ) -> Result<(), AnalysisError> {
        out.clear();
        if channel >= self.channels {
            return Err(AnalysisError::OutOfDomain { field: "channel" });
        }
        if target_buckets == 0 || target_buckets > 65_536 {
            return Err(AnalysisError::InvalidSize {
                field: "target_buckets",
            });
        }
        if self.total_frames == 0 || start_frame >= self.total_frames || end_frame <= start_frame {
            return Ok(());
        }
        let end_clamped = end_frame.min(self.total_frames);
        let span = end_clamped - start_frame;
        let fine = &self.fine_samples[channel];
        let pyramid = &self.levels[channel];

        out.try_reserve(target_buckets)
            .map_err(|_| AnalysisError::InvalidSize {
                field: "target_buckets",
            })?;
        let span_u128 = span as u128;
        let buckets_u128 = target_buckets as u128;
        for b in 0..target_buckets {
            let off0 = usize::try_from((span_u128 * b as u128) / buckets_u128).unwrap_or(span);
            let off1 =
                usize::try_from((span_u128 * (b as u128 + 1)) / buckets_u128).unwrap_or(span);
            let f0 = start_frame + off0;
            let f1 = (start_frame + off1).max(f0 + 1).min(end_clamped);

            let mut acc = MipBucket {
                min: f32::INFINITY,
                max: f32::NEG_INFINITY,
                sum_sq: 0.0,
                frames: 0,
            };

            // Decompose [f0, f1) hierarchically across mip levels in O(log N), scanning fine
            // samples only for sub-base-bucket fragments (< BASE_BUCKET_FRAMES at each edge).
            Self::accumulate_range(fine, pyramid, f0, f1, &mut acc);

            if acc.frames == 0 {
                acc.min = 0.0;
                acc.max = 0.0;
            }
            out.push(acc.to_waveform_bucket());
        }
        Ok(())
    }

    fn accumulate_range(
        fine: &[f32],
        pyramid: &[MipLevel],
        mut lo: usize,
        hi: usize,
        acc: &mut MipBucket,
    ) {
        while lo < hi {
            let mut consumed = false;
            for level in pyramid.iter().rev() {
                let s = level.frames_per_bucket;
                if lo.is_multiple_of(s) && hi - lo >= s {
                    let cur = level.buckets[lo / s];
                    acc.min = acc.min.min(cur.min);
                    acc.max = acc.max.max(cur.max);
                    acc.sum_sq += cur.sum_sq;
                    acc.frames += cur.frames;
                    lo += s;
                    consumed = true;
                    break;
                }
            }
            if !consumed {
                let next_aligned = lo
                    .div_ceil(BASE_BUCKET_FRAMES)
                    .saturating_mul(BASE_BUCKET_FRAMES);
                let stop = if next_aligned == lo {
                    hi.min(lo + BASE_BUCKET_FRAMES)
                } else {
                    hi.min(next_aligned)
                };
                for &sample in &fine[lo..stop] {
                    acc.min = acc.min.min(sample);
                    acc.max = acc.max.max(sample);
                    acc.sum_sq += f64::from(sample) * f64::from(sample);
                    acc.frames += 1;
                }
                lo = stop;
            }
        }
    }
}
