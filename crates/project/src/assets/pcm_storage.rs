//! Pure storage prices for the existing canonical PCM encoding.
use super::{AssetError, CanonicalAsset, PcmShape};
use crate::snapshot_storage::{SnapshotStorageBytes, arc_body, bytes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CanonicalPcmStorageQuote {
    retained: SnapshotStorageBytes,
    construction: SnapshotStorageBytes,
}
impl CanonicalPcmStorageQuote {
    pub fn for_shape(shape: PcmShape) -> Result<Self, AssetError> {
        let length =
            usize::try_from(shape.byte_length()?).map_err(|_| AssetError::LengthOverflow)?;
        let encoded = bytes::<u8>(length).map_err(|_| AssetError::LengthOverflow)?;
        let retained = arc_body::<CanonicalAsset>()
            .and_then(|body| body.add(encoded))
            .map_err(|_| AssetError::LengthOverflow)?;
        // One conservative extra encoded population covers transient ownership
        // while turning the Vec into boxed bytes. Allocator metadata is excluded.
        let construction = retained
            .add(encoded)
            .map_err(|_| AssetError::LengthOverflow)?;
        Ok(Self {
            retained,
            construction,
        })
    }
    /// Full independently priced Arc body and exact encoded bytes, no wrapper.
    pub const fn retained_bytes(self) -> SnapshotStorageBytes {
        self.retained
    }
    pub const fn construction_bytes(self) -> SnapshotStorageBytes {
        self.construction
    }
}

#[cfg(test)]
mod tests;
