//! Waveform overview.
use super::*;

/// Typed audio channel selector for waveform overview queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[must_use]
pub struct WaveformChannel(usize);

impl WaveformChannel {
    /// Left or mono channel (`0`).
    pub const LEFT: Self = Self(0);
    /// Right stereo channel (`1`).
    pub const RIGHT: Self = Self(1);

    /// Construct a typed channel index.
    pub const fn new(channel: usize) -> Self {
        Self(channel)
    }

    /// Underlying zero-based channel index.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

/// Typed frame offset inside a waveform recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[must_use]
pub struct WaveformFrame(usize);

impl WaveformFrame {
    /// Recording origin (`frame 0`).
    pub const ZERO: Self = Self(0);

    /// Construct a typed frame position.
    pub const fn new(frame: usize) -> Self {
        Self(frame)
    }

    /// Underlying frame offset.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

/// Validated bucket resolution for waveform overview queries (`2..=65_536`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct WaveformBucketCount(usize);

impl WaveformBucketCount {
    /// Minimum bucket count needed to form a visible waveform band.
    pub const MIN: usize = 2;
    /// Maximum bucket count matching [`WaveformMipmap::query_range`]'s allocation bound.
    pub const MAX: usize = 65_536;
    /// Default balanced overview resolution (`256` buckets).
    pub const DEFAULT: Self = Self(256);

    /// Construct a validated bucket count within `2..=65_536`.
    pub fn new(buckets: usize) -> Result<Self, VizError> {
        if !(Self::MIN..=Self::MAX).contains(&buckets) {
            return Err(VizError::OutOfRange {
                field: "target_buckets",
                min: Self::MIN,
                max: Self::MAX,
            });
        }
        Ok(Self(buckets))
    }

    /// Underlying bucket count.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl Default for WaveformBucketCount {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Display options for [`build_waveform_overview_scene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct WaveformViewSpec {
    pub channel: WaveformChannel,
    pub start_frame: WaveformFrame,
    pub end_frame: WaveformFrame,
    pub target_buckets: WaveformBucketCount,
    pub playhead_frame: Option<WaveformFrame>,
    pub loop_range: Option<(WaveformFrame, WaveformFrame)>,
}

/// Build a 2D multi-resolution waveform overview scene with peak/RMS bands, loop band, and playhead.
#[allow(clippy::cast_precision_loss)]
pub fn build_waveform_overview_scene(
    mipmap: &WaveformMipmap,
    spec: &WaveformViewSpec,
    scene: &mut VizScene,
) {
    scene.clear();
    scene.title = "Waveform Overview".to_owned();

    // Center 0 line.
    scene.push(VizPrimitive::GridLine {
        start: VizPoint::new(0.0, 0.5),
        end: VizPoint::new(1.0, 0.5),
        role: VizRole::GridMajor,
    });

    let start = spec.start_frame.as_usize();
    let end = spec.end_frame.as_usize();
    let span = end.saturating_sub(start).max(1) as f32;
    if let Some((ls, le)) = spec.loop_range
        && le > ls
    {
        let x0 = ((ls.as_usize().saturating_sub(start)) as f32 / span).clamp(0.0, 1.0);
        let x1 = ((le.as_usize().saturating_sub(start)) as f32 / span).clamp(0.0, 1.0);
        if x1 > x0 {
            scene.push(VizPrimitive::RangeBand {
                horizontal: false,
                start: x0,
                end: x1,
                role: VizRole::MarkerLoop,
            });
        }
    }

    let mut buckets: Vec<WaveformBucket> = Vec::new();
    let clamped_end = end.min(mipmap.total_frames());
    if clamped_end > start
        && mipmap
            .query_range(
                spec.channel.as_usize(),
                start,
                clamped_end,
                spec.target_buckets.as_usize(),
                &mut buckets,
            )
            .is_ok()
        && buckets.len() >= 2
    {
        // Map returned buckets strictly across their true fraction of [start_frame, end_frame)
        // so playhead and loop markers stay sample-aligned when viewing past recording end.
        let active_width = ((clamped_end - start) as f32 / span).clamp(0.0, 1.0);
        let denom = (buckets.len() - 1) as f32;
        let mut xs = Vec::with_capacity(buckets.len());
        let mut peak_top = Vec::with_capacity(buckets.len());
        let mut peak_bot = Vec::with_capacity(buckets.len());
        let mut rms_top = Vec::with_capacity(buckets.len());
        let mut rms_bot = Vec::with_capacity(buckets.len());
        for (i, b) in buckets.iter().enumerate() {
            let x = (i as f32 / denom) * active_width;
            xs.push(x);
            peak_top.push(0.5 - 0.5 * b.max.clamp(-1.0, 1.0));
            peak_bot.push(0.5 - 0.5 * b.min.clamp(-1.0, 1.0));
            let r = b.rms.clamp(0.0, 1.0);
            rms_top.push(0.5 - 0.5 * r);
            rms_bot.push(0.5 + 0.5 * r);
        }
        scene.push(VizPrimitive::MinMaxBand {
            xs: xs.clone(),
            y_top: peak_top,
            y_bottom: peak_bot,
            role: VizRole::FillPrimary,
        });
        scene.push(VizPrimitive::MinMaxBand {
            xs,
            y_top: rms_top,
            y_bottom: rms_bot,
            role: VizRole::PrimaryTrace,
        });
    }

    if let Some(playhead) = spec.playhead_frame
        && playhead >= spec.start_frame
        && playhead <= spec.end_frame
    {
        let x = ((playhead.as_usize() - start) as f32 / span).clamp(0.0, 1.0);
        scene.push(VizPrimitive::MarkerLine {
            horizontal: false,
            pos: x,
            label: None,
            role: VizRole::MarkerPlayhead,
        });
    }
}
