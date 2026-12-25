//! Memory-only Project I/O asset verification, outside ProjectDocument.
//!
//! Canonical assets contain authored source bytes. Preparation exposes separate,
//! nonserialized DSP images; those are never canonical asset encodings. External
//! readers must enforce trusted streaming/read/allocation budgets before owning
//! source bytes. This module does not read files, extract archives or relink paths.

mod pcm_storage;
mod preparation;
pub use preparation::{
    DerivedPcm, DerivedPcmFrame, DerivedPcmRegion, PcmPreparationAlgorithm, PcmPreparationError,
    PcmPreparationGeometry, PcmPreparationKey, PcmPreparationLimits, PcmPreparationProfile,
    PcmPreparationQuote, PcmPreparationWork, PreparedFrameCount, prepare_derived_pcm,
};
mod snapshot_backing;
pub use pcm_storage::CanonicalPcmStorageQuote;

use std::{
    fmt,
    num::{NonZeroU32, NonZeroU64},
    str::FromStr,
    sync::Arc,
};

use perty_core::DeviceSampleRate;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};
use thiserror::Error;

mod collection;
pub use collection::*;
mod identity;
pub use identity::*;
mod pcm;
pub use pcm::*;
#[cfg(test)]
mod storage_original;

#[derive(Debug, Error)]
pub enum AssetError {
    #[error("canonical PCM storage requires {required:?}, available {available:?}")]
    StorageBudget {
        required: crate::snapshot_storage::SnapshotStorageBytes,
        available: crate::snapshot_storage::SnapshotStorageBytes,
    },
    #[error("canonical PCM allocation capacity exceeds its admitted backing quote")]
    StorageCapacity,
    #[error("an asset ID must be sha256: followed by 64 lowercase hexadecimal digits")]
    InvalidId,
    #[error("canonical PCM has an invalid or truncated PTYPCM2 header")]
    InvalidHeader,
    #[error("PCM sample rate, channel count and frame count must be positive")]
    EmptyShape,
    #[error("canonical PCM byte-length arithmetic overflowed")]
    LengthOverflow,
    #[error("canonical PCM length mismatch: expected {expected}, found {actual}")]
    LengthMismatch { expected: u64, actual: u64 },
    #[error("canonical PCM contains a non-finite value at interleaved sample {index}")]
    NonFinitePcm { index: usize },
    #[error("asset {0} is missing")]
    Missing(AssetId),
    #[error("asset {id} has encoding {actual:?}, expected {expected:?}")]
    EncodingMismatch {
        id: AssetId,
        expected: AssetEncoding,
        actual: AssetEncoding,
    },
    #[error("equal asset digest {0} has unequal canonical bytes")]
    DigestCollision(AssetId),
    #[error("canonical bytes do not match claimed asset ID {0}")]
    DigestMismatch(AssetId),
    #[error("cannot reserve canonical PCM byte storage: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
}

/// Immutable verified asset. No mutable byte accessor and no path authority.
#[must_use]
pub struct CanonicalAsset {
    id: AssetId,
    encoding: AssetEncoding,
    bytes: Box<[u8]>,
    pcm_shape: Option<PcmShape>,
}

impl fmt::Debug for CanonicalAsset {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CanonicalAsset")
            .field("id", &self.id)
            .field("encoding", &self.encoding)
            .field("byte_length", &self.bytes.len())
            .field("pcm_shape", &self.pcm_shape)
            .finish_non_exhaustive()
    }
}

impl CanonicalAsset {
    /// Transfer verified bytes into immutable ownership without copying payload.
    /// Like from_bytes, this ordinary constructor admits no resource budget.
    /// Bounded recording callers reserve the shared header before using it.
    pub fn into_lease(self) -> CanonicalAssetLease {
        CanonicalAssetLease(Arc::new(self))
    }
    /// Validate already-owned memory. External read limits must be applied
    /// before that memory is allocated; this is not a bounded archive reader.
    pub fn from_bytes(encoding: AssetEncoding, bytes: Box<[u8]>) -> Result<Self, AssetError> {
        let pcm_shape = match encoding {
            AssetEncoding::PcmF32LeV1 => Some(validate_pcm(&bytes)?),
            AssetEncoding::SourceBytesV1 => None,
        };
        Ok(Self {
            id: AssetId::of(&bytes),
            encoding,
            bytes,
            pcm_shape,
        })
    }

    pub fn from_claimed_bytes(
        id: AssetId,
        encoding: AssetEncoding,
        bytes: Box<[u8]>,
    ) -> Result<Self, AssetError> {
        let asset = Self::from_bytes(encoding, bytes)?;
        if asset.id != id {
            return Err(AssetError::DigestMismatch(id));
        }
        Ok(asset)
    }

    /// Canonicalize frame-major interleaved PCM off-thread (L0,R0,L1,R1 for
    /// stereo), retaining every finite bit including signed zero. The caller
    /// supplies that layout; a count alone cannot distinguish planar input.
    /// Shape, interleaved sample count and length must agree.
    pub fn from_pcm(shape: PcmShape, samples: &[f32]) -> Result<Self, AssetError> {
        Self::encode_pcm(shape, samples, false)
    }
    /// Bounded cold conversion into a canonical lease. The caller must reserve
    /// the quoted construction grant before calling; this records no native
    /// source, revision or capture authority.
    pub fn pcm_lease_bounded(
        shape: PcmShape,
        samples: &[f32],
        limit: crate::snapshot_storage::SnapshotStorageBytes,
    ) -> Result<CanonicalAssetLease, AssetError> {
        let quote = CanonicalPcmStorageQuote::for_shape(shape)?;
        if quote.construction_bytes() > limit {
            return Err(AssetError::StorageBudget {
                required: quote.construction_bytes(),
                available: limit,
            });
        }
        Ok(Self::encode_pcm(shape, samples, true)?.into_lease())
    }
    fn encode_pcm(shape: PcmShape, samples: &[f32], bounded: bool) -> Result<Self, AssetError> {
        let expected = shape.byte_length()?;
        let actual = u64::try_from(samples.len())
            .ok()
            .and_then(|count| count.checked_mul(4))
            .and_then(|payload| payload.checked_add(24))
            .ok_or(AssetError::LengthOverflow)?;
        if expected != actual {
            return Err(AssetError::LengthMismatch { expected, actual });
        }
        for (index, sample) in samples.iter().enumerate() {
            if !sample.is_finite() {
                return Err(AssetError::NonFinitePcm { index });
            }
        }
        let length = usize::try_from(expected).map_err(|_| AssetError::LengthOverflow)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length)?;
        if bounded && bytes.capacity() > length {
            return Err(AssetError::StorageCapacity);
        }
        bytes.extend_from_slice(b"PTYPCM2\0");
        bytes.extend_from_slice(&shape.rate.as_device_rate().as_u32().to_le_bytes());
        bytes.extend_from_slice(&shape.channels.as_u32().to_le_bytes());
        bytes.extend_from_slice(&shape.frames.as_u64().to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        Self::from_bytes(AssetEncoding::PcmF32LeV1, bytes.into_boxed_slice())
    }

    pub const fn id(&self) -> AssetId {
        self.id
    }
    pub const fn encoding(&self) -> AssetEncoding {
        self.encoding
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn payload_bytes(&self) -> Result<AssetPayloadBytes, AssetError> {
        u64::try_from(self.bytes.len())
            .map(AssetPayloadBytes)
            .map_err(|_| AssetError::LengthOverflow)
    }
    pub const fn pcm_shape(&self) -> Option<PcmShape> {
        self.pcm_shape
    }
}

#[cfg(test)]
mod tests;
