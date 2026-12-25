//! Canonical payloads are immutable; each retained lease pays its complete body.
use super::*;
crate::snapshot_storage::scalar!(AssetId, AssetEncoding, PcmShape);
crate::snapshot_storage::fields!(CanonicalAsset {
    id,
    encoding,
    bytes,
    pcm_shape
});
crate::snapshot_storage::fields!(CanonicalAssets { assets });

#[cfg(test)]
mod tests;
