//! The canonical asset collection and its leases.
use super::*;

/// Snapshot/lease store for canonical bytes. This is external to the document;
/// immutable Arc leases can outlive removal from a newer store snapshot.
#[derive(Clone, Default)]
#[must_use]
pub struct CanonicalAssets {
    pub(super) assets: Vec<(AssetId, Arc<CanonicalAsset>)>,
}

impl fmt::Debug for CanonicalAssets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CanonicalAssets")
            .field("asset_count", &self.assets.len())
            .finish_non_exhaustive()
    }
}

/// Immutable single-asset lease, separate from a complete store snapshot.
#[derive(Debug, Clone)]
#[must_use]
pub struct CanonicalAssetLease(pub(super) Arc<CanonicalAsset>);

impl CanonicalAssetLease {
    pub fn asset(&self) -> &CanonicalAsset {
        &self.0
    }
}
impl PartialEq for CanonicalAssetLease {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.id == other.0.id
                && self.0.encoding == other.0.encoding
                && self.0.bytes == other.0.bytes)
    }
}
impl Eq for CanonicalAssetLease {}

impl CanonicalAssets {
    pub(crate) fn entry_count(&self) -> usize {
        self.assets.len()
    }
    pub(crate) fn contains(&self, id: AssetId) -> bool {
        self.find(id).is_some()
    }

    /// Only the private store and opaque strong leases can own these Arcs. No
    /// Weak asset capability is exposed: count one cannot gain an external clone.
    pub(crate) fn exclusive_payload_bytes(
        &self,
        id: AssetId,
    ) -> Result<Option<AssetPayloadBytes>, AssetError> {
        let asset = self.find(id).ok_or(AssetError::Missing(id))?;
        if Arc::strong_count(asset) != 1 || Arc::weak_count(asset) != 0 {
            return Ok(None);
        }
        Ok(Some(asset.payload_bytes()?))
    }

    /// Private cold collection cut. Selection is internal and cannot bypass the
    /// exclusivity check; it runs only for objects still exclusively held here.
    pub(crate) fn release_exclusive_where(&mut self, mut selected: impl FnMut(AssetId) -> bool) {
        self.assets
            .retain_mut(|(id, asset)| Arc::get_mut(asset).is_none() || !selected(*id));
    }

    pub(super) fn find(&self, id: AssetId) -> Option<&Arc<CanonicalAsset>> {
        self.assets
            .binary_search_by_key(&id, |(key, _)| *key)
            .ok()
            .and_then(|index| self.assets.get(index).map(|(_, asset)| asset))
    }
    fn insert_shared(&mut self, id: AssetId, asset: Arc<CanonicalAsset>) {
        match self.assets.binary_search_by_key(&id, |(key, _)| *key) {
            Ok(index) => self.assets[index].1 = asset,
            Err(index) => self.assets.insert(index, (id, asset)),
        }
    }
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
        if let Some(existing) = self.find(id) {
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
        self.insert_shared(id, Arc::new(asset));
        Ok(id)
    }

    /// Stage one verified immutable lease without copying its canonical bytes.
    /// A lease is ownership, never a storage reservation or source authority.
    pub fn insert_lease(&mut self, lease: CanonicalAssetLease) -> Result<AssetId, AssetError> {
        let asset = lease.0;
        let id = asset.id;
        if let Some(existing) = self.find(id) {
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
        self.insert_shared(id, asset);
        Ok(id)
    }

    pub fn get(&self, id: AssetId, expected: AssetEncoding) -> Result<&CanonicalAsset, AssetError> {
        let asset = self.find(id).ok_or(AssetError::Missing(id))?;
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
        let asset = self.find(id).ok_or(AssetError::Missing(id))?;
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
        let mut selected = Self::default();
        for (id, expected) in references {
            let asset = self.find(id).ok_or(AssetError::Missing(id))?;
            if asset.encoding != expected {
                return Err(AssetError::EncodingMismatch {
                    id,
                    expected,
                    actual: asset.encoding,
                });
            }
            // Repeated references select the same immutable Arc by construction.
            selected.insert_shared(id, Arc::clone(asset));
        }
        Ok(selected)
    }

    /// Keep admitted collision evidence until explicit exclusive orphan collection,
    /// including no-longer-referenced bytes. Reimport after collection is fresh admission.
    pub(crate) fn retain_admitted(&self, incoming: &Self) -> Result<Self, AssetError> {
        let mut candidate = self.clone();
        for (id, asset) in &incoming.assets {
            if let Some(existing) = candidate.find(*id) {
                // Shared immutable payloads already prove exact bytes/encoding;
                // independently admitted objects must still compare both.
                if Arc::ptr_eq(existing, asset) {
                    continue;
                }
                if existing.bytes != asset.bytes {
                    return Err(AssetError::DigestCollision(*id));
                }
                if existing.encoding != asset.encoding {
                    return Err(AssetError::EncodingMismatch {
                        id: *id,
                        expected: existing.encoding,
                        actual: asset.encoding,
                    });
                }
            } else {
                candidate.insert_shared(*id, Arc::clone(asset));
            }
        }
        Ok(candidate)
    }

    pub fn iter(&self) -> impl Iterator<Item = &CanonicalAsset> {
        self.assets.iter().map(|(_, asset)| asset.as_ref())
    }
}
