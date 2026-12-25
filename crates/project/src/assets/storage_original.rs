//! Frozen complete parent asset-store methods; only the store type is renamed.
use super::*;
use std::collections::BTreeMap;
#[derive(Clone, Default)]
#[must_use]
pub struct OriginalAssets {
    assets: BTreeMap<AssetId, Arc<CanonicalAsset>>,
}

impl fmt::Debug for OriginalAssets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OriginalAssets")
            .field("asset_count", &self.assets.len())
            .finish_non_exhaustive()
    }
}

impl OriginalAssets {
    /// Stage complete asset admission on a new snapshot. A failed item drops
    /// the candidate and leaves this store unchanged. Application must publish
    /// this together with its document/allocation candidate under its revision.
    #[must_use = "publish the admitted snapshot together with its validated document candidate"]
    pub fn admit_batch(
        &self,
        assets: impl IntoIterator<Item = CanonicalAsset>,
    ) -> Result<Self, AssetError> {
        let mut candidate = self.clone();
        for asset in assets {
            let _inserted_id = candidate.insert(asset)?;
        }
        Ok(candidate)
    }

    /// Verify before insertion. Failure leaves the previous store unchanged.
    /// Equal digest entries still compare bytes; hashes never prove equality.
    pub fn insert(&mut self, asset: CanonicalAsset) -> Result<AssetId, AssetError> {
        let id = asset.id;
        if let Some(existing) = self.assets.get(&id) {
            if existing.bytes != asset.bytes {
                return Err(AssetError::DigestCollision(id));
            }
            if existing.encoding != asset.encoding {
                return Err(AssetError::EncodingMismatch {
                    id,
                    expected: existing.encoding,
                    actual: asset.encoding,
                });
            }
            return Ok(id);
        }
        self.assets.insert(id, Arc::new(asset));
        Ok(id)
    }

    /// Stage one verified immutable lease without copying its canonical bytes.
    /// A lease is ownership, never a storage reservation or source authority.
    pub fn insert_lease(&mut self, lease: CanonicalAssetLease) -> Result<AssetId, AssetError> {
        let asset = lease.0;
        let id = asset.id;
        if let Some(existing) = self.assets.get(&id) {
            if Arc::ptr_eq(existing, &asset) {
                return Ok(id);
            }
            if existing.bytes != asset.bytes {
                return Err(AssetError::DigestCollision(id));
            }
            if existing.encoding != asset.encoding {
                return Err(AssetError::EncodingMismatch {
                    id,
                    expected: existing.encoding,
                    actual: asset.encoding,
                });
            }
            return Ok(id);
        }
        self.assets.insert(id, asset);
        Ok(id)
    }

    pub fn get(&self, id: AssetId, expected: AssetEncoding) -> Result<&CanonicalAsset, AssetError> {
        let asset = self.assets.get(&id).ok_or(AssetError::Missing(id))?;
        if asset.encoding != expected {
            return Err(AssetError::EncodingMismatch {
                id,
                expected,
                actual: asset.encoding,
            });
        }
        Ok(asset)
    }

    pub fn lease(
        &self,
        id: AssetId,
        expected: AssetEncoding,
    ) -> Result<CanonicalAssetLease, AssetError> {
        let asset = self.assets.get(&id).ok_or(AssetError::Missing(id))?;
        if asset.encoding != expected {
            return Err(AssetError::EncodingMismatch {
                id,
                expected,
                actual: asset.encoding,
            });
        }
        Ok(CanonicalAssetLease(Arc::clone(asset)))
    }

    /// Application capture of exactly the referenced canonical payload leases.
    pub(crate) fn referenced_snapshot(
        &self,
        references: impl IntoIterator<Item = (AssetId, AssetEncoding)>,
    ) -> Result<Self, AssetError> {
        let mut selected = BTreeMap::new();
        for (id, expected) in references {
            let asset = self.assets.get(&id).ok_or(AssetError::Missing(id))?;
            if asset.encoding != expected {
                return Err(AssetError::EncodingMismatch {
                    id,
                    expected,
                    actual: asset.encoding,
                });
            }
            // Repeated references select the same immutable Arc by construction.
            selected.insert(id, Arc::clone(asset));
        }
        Ok(Self { assets: selected })
    }

    /// Keep owner-lifetime collision evidence, including no-longer-referenced bytes.
    pub(crate) fn retain_admitted(&self, incoming: &Self) -> Result<Self, AssetError> {
        let mut candidate = self.clone();
        for (id, asset) in &incoming.assets {
            match candidate.assets.entry(*id) {
                std::collections::btree_map::Entry::Occupied(existing) => {
                    // Shared immutable payloads already prove exact bytes/encoding;
                    // independently admitted objects must still compare both.
                    if Arc::ptr_eq(existing.get(), asset) {
                        continue;
                    }
                    if existing.get().bytes != asset.bytes {
                        return Err(AssetError::DigestCollision(*id));
                    }
                    if existing.get().encoding != asset.encoding {
                        return Err(AssetError::EncodingMismatch {
                            id: *id,
                            expected: existing.get().encoding,
                            actual: asset.encoding,
                        });
                    }
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Arc::clone(asset));
                }
            }
        }
        Ok(candidate)
    }

    pub fn iter(&self) -> impl Iterator<Item = &CanonicalAsset> {
        self.assets.values().map(AsRef::as_ref)
    }
}
