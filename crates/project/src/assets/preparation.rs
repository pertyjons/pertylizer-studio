//! Cold, derived renderer PCM. Never canonical bytes or a native asset encoding.
use super::*;
use crate::{
    sampling::SampleRegion,
    snapshot_storage::{SnapshotStorageBytes, SnapshotStorageError, bytes},
};
use perty_core::SampleCount;

mod geometry;
pub use geometry::{DerivedPcmFrame, DerivedPcmRegion, PcmPreparationGeometry, PreparedFrameCount};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub enum PcmPreparationAlgorithm {
    LinearClampedV1,
}

/// Integer target rates avoid floating-point cache identity. No implicit profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct PcmPreparationProfile {
    rate: DeviceSampleRate,
    algorithm: PcmPreparationAlgorithm,
}
impl PcmPreparationProfile {
    pub fn linear_clamped_v1(rate: DeviceSampleRate) -> Result<Self, PcmPreparationError> {
        if rate.as_u32() == 0 {
            return Err(PcmPreparationError::TargetRate);
        }
        Ok(Self {
            rate,
            algorithm: PcmPreparationAlgorithm::LinearClampedV1,
        })
    }
    pub const fn rate(self) -> DeviceSampleRate {
        self.rate
    }
    pub const fn algorithm(self) -> PcmPreparationAlgorithm {
        self.algorithm
    }
}

/// Cache identity includes the selected source region; crops cannot share an
/// image whose interpolation read outside their authored region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmPreparationKey {
    source: AssetId,
    region: SampleRegion,
    profile: PcmPreparationProfile,
}
impl PcmPreparationKey {
    pub const fn source(self) -> AssetId {
        self.source
    }
    pub const fn region(self) -> SampleRegion {
        self.region
    }
    pub const fn profile(self) -> PcmPreparationProfile {
        self.profile
    }
}
impl std::hash::Hash for PcmPreparationKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.source, state);
        std::hash::Hash::hash(&self.profile, state);
        std::hash::Hash::hash(&self.region.start().as_u64(), state);
        std::hash::Hash::hash(&self.region.end().as_u64(), state);
    }
}

/// One work unit is one output scalar evaluation, with at most two source reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct PcmPreparationWork(u64);
impl PcmPreparationWork {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct PcmPreparationLimits {
    /// Inline result, actual output capacity and independently priced source lease.
    pub storage: SnapshotStorageBytes,
    pub work: PcmPreparationWork,
}

#[derive(Debug, Error)]
pub enum PcmPreparationError {
    #[error("PCM preparation requires a positive integer target rate")]
    TargetRate,
    #[error("PCM preparation requires canonical PCM source encoding")]
    Encoding,
    #[error("PCM preparation region or geometry is invalid or overflows")]
    Geometry,
    #[error("PCM preparation subregion contains no derived grid positions")]
    CollapsedRegion,
    #[error("PCM preparation storage requires {required:?}, available {available:?}")]
    StorageLimit {
        required: SnapshotStorageBytes,
        available: SnapshotStorageBytes,
    },
    #[error("PCM preparation work requires {required:?}, available {available:?}")]
    WorkLimit {
        required: PcmPreparationWork,
        available: PcmPreparationWork,
    },
    #[error("PCM preparation interpolation exceeds the finite f32 domain")]
    Numeric,
    #[error(transparent)]
    Asset(#[from] AssetError),
    #[error(transparent)]
    Storage(#[from] SnapshotStorageError),
    #[error("PCM preparation allocation: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmPreparationQuote {
    geometry: PcmPreparationGeometry,
    values: SampleCount,
    work: PcmPreparationWork,
    source: SnapshotStorageBytes,
    storage: SnapshotStorageBytes,
}
impl PcmPreparationQuote {
    /// Advisory price; preparation recomputes it for its actual source lease.
    pub fn for_source(
        shape: PcmShape,
        region: SampleRegion,
        profile: PcmPreparationProfile,
    ) -> Result<Self, PcmPreparationError> {
        let geometry = PcmPreparationGeometry::for_source(shape, region, profile)?;
        let values = geometry
            .frames()
            .as_usize()
            .checked_mul(
                usize::try_from(shape.channels().as_u32())
                    .map_err(|_| PcmPreparationError::Geometry)?,
            )
            .ok_or(PcmPreparationError::Geometry)?;
        let work = match profile.algorithm {
            PcmPreparationAlgorithm::LinearClampedV1 => PcmPreparationWork::new(
                u64::try_from(values).map_err(|_| PcmPreparationError::Geometry)?,
            ),
        };
        let source = CanonicalPcmStorageQuote::for_shape(shape)?.retained_bytes();
        let storage = bytes::<DerivedPcm>(1)?
            .add(source)?
            .add(bytes::<f32>(values)?)?;
        Ok(Self {
            geometry,
            values: SampleCount::new(values),
            work,
            source,
            storage,
        })
    }
    pub const fn frames(self) -> PreparedFrameCount {
        self.geometry.frames()
    }
    pub const fn geometry(self) -> PcmPreparationGeometry {
        self.geometry
    }
    pub const fn values(self) -> SampleCount {
        self.values
    }
    pub const fn work(self) -> PcmPreparationWork {
        self.work
    }
    pub const fn storage_bytes(self) -> SnapshotStorageBytes {
        self.storage
    }
}

/// Owns its precise source lease and derived interleaved PCM. Callers separately
/// price subsequent Core copies, cache containers or shared result wrappers.
#[must_use]
pub struct DerivedPcm {
    source: CanonicalAssetLease,
    geometry: PcmPreparationGeometry,
    values: Vec<f32>,
    storage: SnapshotStorageBytes,
}
impl DerivedPcm {
    pub fn source(&self) -> &CanonicalAssetLease {
        &self.source
    }
    pub const fn profile(&self) -> PcmPreparationProfile {
        self.geometry.profile()
    }
    pub const fn geometry(&self) -> PcmPreparationGeometry {
        self.geometry
    }
    pub fn key(&self) -> PcmPreparationKey {
        PcmPreparationKey {
            source: self.source.asset().id(),
            region: self.geometry.source_region(),
            profile: self.geometry.profile(),
        }
    }
    /// Cold cache-hit validation. A lookup key alone never proves byte equality;
    /// independently admitted sources with an equal digest still compare bytes.
    /// The source comparison is bounded by the caller's admitted source size,
    /// separately from the output-scalar preparation work quote.
    pub fn can_reuse_for(
        &self,
        source: &CanonicalAssetLease,
        region: SampleRegion,
        profile: PcmPreparationProfile,
    ) -> Result<bool, PcmPreparationError> {
        if source.asset().encoding() != AssetEncoding::PcmF32LeV1 {
            return Err(PcmPreparationError::Encoding);
        }
        if source.asset().id() == self.source.asset().id() && self.source != *source {
            return Err(AssetError::DigestCollision(source.asset().id()).into());
        }
        Ok(self.key()
            == PcmPreparationKey {
                source: source.asset().id(),
                region,
                profile,
            })
    }
    pub const fn frames(&self) -> PreparedFrameCount {
        self.geometry.frames()
    }
    pub fn interleaved(&self) -> &[f32] {
        &self.values
    }
    pub const fn storage_bytes(&self) -> SnapshotStorageBytes {
        self.storage
    }
    /// Transfers the owned image without copying its scalar buffer. The source
    /// lease and admitted geometry travel with it; consumers price any further
    /// preparation and validate regions against this image independently.
    pub fn into_parts(self) -> (CanonicalAssetLease, PcmPreparationGeometry, Vec<f32>) {
        (self.source, self.geometry, self.values)
    }
}

fn interpolate(
    left: f32,
    right: f32,
    remainder: u32,
    divisor: u32,
) -> Result<f32, PcmPreparationError> {
    // Exact source-grid positions preserve signed zero and all original bits.
    if remainder == 0 || left.to_bits() == right.to_bits() {
        return Ok(left);
    }
    let fraction = f64::from(remainder) / f64::from(divisor);
    let value = f64::from(left) + (f64::from(right) - f64::from(left)) * fraction;
    if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
        return Err(PcmPreparationError::Numeric);
    }
    // The explicit check proves the conversion fits; binary32 quantization is
    // part of this versioned DSP profile, never a canonical-source rewrite.
    #[allow(clippy::cast_possible_truncation)]
    let output = value as f32;
    Ok(output)
}

pub fn prepare_derived_pcm(
    source: &CanonicalAssetLease,
    region: SampleRegion,
    profile: PcmPreparationProfile,
    limits: PcmPreparationLimits,
) -> Result<DerivedPcm, PcmPreparationError> {
    match profile.algorithm {
        PcmPreparationAlgorithm::LinearClampedV1 => prepare_linear(source, region, profile, limits),
    }
}

fn prepare_linear(
    source: &CanonicalAssetLease,
    region: SampleRegion,
    profile: PcmPreparationProfile,
    limits: PcmPreparationLimits,
) -> Result<DerivedPcm, PcmPreparationError> {
    let asset = source.asset();
    if asset.encoding() != AssetEncoding::PcmF32LeV1 {
        return Err(PcmPreparationError::Encoding);
    }
    let shape = asset.pcm_shape().ok_or(PcmPreparationError::Geometry)?;
    let quote = PcmPreparationQuote::for_source(shape, region, profile)?;
    if quote.storage > limits.storage {
        return Err(PcmPreparationError::StorageLimit {
            required: quote.storage,
            available: limits.storage,
        });
    }
    if quote.work > limits.work {
        return Err(PcmPreparationError::WorkLimit {
            required: quote.work,
            available: limits.work,
        });
    }
    let mut output = Vec::new();
    output.try_reserve_exact(quote.values.as_usize())?;
    let storage = bytes::<DerivedPcm>(1)?
        .add(quote.source)?
        .add(bytes::<f32>(output.capacity())?)?;
    if storage > limits.storage {
        return Err(PcmPreparationError::StorageLimit {
            required: storage,
            available: limits.storage,
        });
    }
    let payload = asset
        .bytes()
        .get(24..)
        .ok_or(PcmPreparationError::Geometry)?;
    let (scalars, trailing) = payload.as_chunks::<4>();
    if !trailing.is_empty() {
        return Err(PcmPreparationError::Geometry);
    }
    let channels =
        usize::try_from(shape.channels().as_u32()).map_err(|_| PcmPreparationError::Geometry)?;
    let start =
        usize::try_from(region.start().as_u64()).map_err(|_| PcmPreparationError::Geometry)?;
    let end = usize::try_from(region.end().as_u64()).map_err(|_| PcmPreparationError::Geometry)?;
    let target_rate = profile.rate.as_u32();
    for frame in 0..quote.frames().as_usize() {
        let phase = u128::try_from(frame)
            .map_err(|_| PcmPreparationError::Geometry)?
            .checked_mul(u128::from(shape.rate().as_device_rate().as_u32()))
            .ok_or(PcmPreparationError::Geometry)?;
        let index = usize::try_from(phase / u128::from(target_rate))
            .map_err(|_| PcmPreparationError::Geometry)?;
        let left = start
            .checked_add(index)
            .filter(|index| *index < end)
            .ok_or(PcmPreparationError::Geometry)?;
        let right = left
            .checked_add(1)
            .filter(|index| *index < end)
            .unwrap_or(left);
        let remainder = u32::try_from(phase % u128::from(target_rate))
            .map_err(|_| PcmPreparationError::Geometry)?;
        for channel in 0..channels {
            let read = |frame: usize| -> Result<f32, PcmPreparationError> {
                let index = frame
                    .checked_mul(channels)
                    .and_then(|index| index.checked_add(channel))
                    .ok_or(PcmPreparationError::Geometry)?;
                let bytes = scalars.get(index).ok_or(PcmPreparationError::Geometry)?;
                Ok(f32::from_le_bytes(*bytes))
            };
            output.push(interpolate(
                read(left)?,
                read(right)?,
                remainder,
                target_rate,
            )?);
        }
    }
    Ok(DerivedPcm {
        source: source.clone(),
        geometry: quote.geometry(),
        values: output,
        storage,
    })
}

#[cfg(test)]
mod tests;
