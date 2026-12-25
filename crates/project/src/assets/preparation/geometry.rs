//! Boundary projection for the selected-region derived PCM grid.
use super::{PcmPreparationError, PcmPreparationProfile};
use crate::{
    assets::{PcmShape, SourceSampleRate},
    sampling::{SampleFrame, SampleFrameLength, SampleRegion},
};

/// Count of frames in a derived/prepared PCM image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[must_use]
pub struct PreparedFrameCount(usize);

impl PreparedFrameCount {
    pub const ZERO: Self = Self(0);

    pub const fn new(frames: usize) -> Self {
        Self(frames)
    }

    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl From<usize> for PreparedFrameCount {
    fn from(frames: usize) -> Self {
        Self(frames)
    }
}

impl From<PreparedFrameCount> for usize {
    fn from(count: PreparedFrameCount) -> Self {
        count.0
    }
}

/// Offset in a derived PCM image, distinct from an authored source offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct DerivedPcmFrame(usize);

impl DerivedPcmFrame {
    pub const fn new(frame: usize) -> Self {
        Self(frame)
    }

    pub const fn as_usize(self) -> usize {
        self.0
    }
}

/// A nonempty half-open interval in a derived PCM image. Never serialized as
/// an authored region, even when source and target rates happen to be equal.
///
/// ```compile_fail
/// use perty_project::{assets::DerivedPcmRegion, sampling::SampleRegion};
/// fn authored_region(derived: DerivedPcmRegion) -> SampleRegion {
///     derived
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct DerivedPcmRegion {
    start: DerivedPcmFrame,
    end: DerivedPcmFrame,
}

impl DerivedPcmRegion {
    /// Checks ordering only. Consumers accepting arbitrary derived regions must
    /// also validate them against their actual image's frame count. Projected
    /// regions from `PcmPreparationGeometry` already satisfy that bound for
    /// the geometry's image.
    pub fn new(start: DerivedPcmFrame, end: DerivedPcmFrame) -> Result<Self, PcmPreparationError> {
        if start >= end {
            return Err(PcmPreparationError::Geometry);
        }
        Ok(Self { start, end })
    }

    pub const fn start(self) -> DerivedPcmFrame {
        self.start
    }

    pub const fn end(self) -> DerivedPcmFrame {
        self.end
    }

    pub const fn length(self) -> PreparedFrameCount {
        PreparedFrameCount::new(self.end.0 - self.start.0)
    }
}

/// An allocation-free projection into one selected-region renderer image.
///
/// A source boundary `b` becomes `ceil((b - origin) * target / source)`.
/// Thus a half-open source interval selects exactly the derived grid positions
/// whose source phases lie inside it. The selection origin becomes zero and
/// its end becomes the exact prepared frame count. This is a derived DSP law,
/// never a rewrite of authored or persisted frame positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmPreparationGeometry {
    region: SampleRegion,
    source_rate: SourceSampleRate,
    profile: PcmPreparationProfile,
    frames: PreparedFrameCount,
}

impl PcmPreparationGeometry {
    pub fn for_source(
        shape: PcmShape,
        region: SampleRegion,
        profile: PcmPreparationProfile,
    ) -> Result<Self, PcmPreparationError> {
        let count = region
            .end()
            .as_u64()
            .checked_sub(region.start().as_u64())
            .filter(|count| *count > 0)
            .ok_or(PcmPreparationError::Geometry)?;
        if region.end().as_u64() > shape.frames().as_u64() {
            return Err(PcmPreparationError::Geometry);
        }
        let frames = project_distance(count, shape.rate(), profile)?;
        Ok(Self {
            region,
            source_rate: shape.rate(),
            profile,
            frames: PreparedFrameCount::new(
                usize::try_from(frames).map_err(|_| PcmPreparationError::Geometry)?,
            ),
        })
    }

    pub const fn source_region(self) -> SampleRegion {
        self.region
    }

    pub const fn profile(self) -> PcmPreparationProfile {
        self.profile
    }

    pub const fn frames(self) -> PreparedFrameCount {
        self.frames
    }

    /// Includes the selected region's exclusive end. Outside boundaries fail;
    /// they are never clamped to another authored position.
    pub fn project_boundary(
        self,
        boundary: SampleFrame,
    ) -> Result<DerivedPcmFrame, PcmPreparationError> {
        if boundary < self.region.start() || boundary > self.region.end() {
            return Err(PcmPreparationError::Geometry);
        }
        let distance = boundary
            .as_u64()
            .checked_sub(self.region.start().as_u64())
            .ok_or(PcmPreparationError::Geometry)?;
        let frame = project_distance(distance, self.source_rate, self.profile)?;
        Ok(DerivedPcmFrame::new(
            usize::try_from(frame).map_err(|_| PcmPreparationError::Geometry)?,
        ))
    }

    /// Projects a crop-contained subregion, including a loop's boundaries.
    /// A positive source interval can contain no derived grid positions during
    /// downsampling. Such a region is refused explicitly instead of widening it
    /// or silently dropping the loop. Crossfade and playback-direction laws
    /// remain the consumer's separate responsibility.
    pub fn project_region(
        self,
        region: SampleRegion,
    ) -> Result<DerivedPcmRegion, PcmPreparationError> {
        let start = self.project_boundary(region.start())?;
        let end = self.project_boundary(region.end())?;
        DerivedPcmRegion::new(start, end).map_err(|_| PcmPreparationError::CollapsedRegion)
    }

    /// Projects a source-rate frame duration (such as a loop crossfade length)
    /// into derived-grid frames using ceiling scaling so nonzero durations do
    /// not silently collapse to zero under downsampling.
    pub fn project_length(
        self,
        length: SampleFrameLength,
    ) -> Result<DerivedPcmFrame, PcmPreparationError> {
        let frame = project_distance(length.as_u64(), self.source_rate, self.profile)?;
        Ok(DerivedPcmFrame::new(
            usize::try_from(frame).map_err(|_| PcmPreparationError::Geometry)?,
        ))
    }
}

fn project_distance(
    distance: u64,
    source_rate: SourceSampleRate,
    profile: PcmPreparationProfile,
) -> Result<u64, PcmPreparationError> {
    // Both rates were validated at construction. Wide arithmetic preserves
    // exact boundary identity even beyond f64's integer precision.
    let numerator = u128::from(distance)
        .checked_mul(u128::from(profile.rate().as_u32()))
        .ok_or(PcmPreparationError::Geometry)?;
    let divisor = u128::from(source_rate.as_device_rate().as_u32());
    let frames = numerator
        .checked_add(divisor - 1)
        .and_then(|value| value.checked_div(divisor))
        .ok_or(PcmPreparationError::Geometry)?;
    u64::try_from(frames).map_err(|_| PcmPreparationError::Geometry)
}
