//! Bank/PCM/lease backing. Capture ownership and later IR/plan pins remain separate.
use super::*;
use perty_project::assets::CanonicalAsset;
use std::{alloc::Layout, sync::atomic::AtomicUsize};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerBankEntries(usize);
impl SamplerBankEntries {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerBankStorageQuote {
    bank: SamplerBankEntries,
    zones: SamplerBankEntries,
    before: PreparedBytes,
    arrays: PreparedBytes,
    leases: PreparedBytes,
    new_pcm: PreparedBytes,
    staging: PreparedBytes,
    construction: PreparedBytes,
    retained: PreparedBytes,
}
impl SamplerBankStorageQuote {
    pub(super) fn for_map(
        bank: &SamplerResourceBank,
        node: &SamplerDefinition,
        profile: PcmPreparationProfile,
    ) -> Result<Self> {
        let snapshot = &bank.capture;
        let data = snapshot.document().data();
        let map = data
            .sampling
            .maps()
            .iter()
            .find(|map| map.id() == node.map)
            .ok_or(BridgeError::Unsupported("map identity"))?;
        Self::for_map_shape(
            snapshot,
            map,
            profile,
            SamplerBankEntries::new(
                bank.samples
                    .len()
                    .checked_add(map.zones().len())
                    .ok_or(BridgeError::Layout("bank entries"))?
                    .max(data.sampling.samples().len()),
            ),
            bank.storage_backing_bytes()?,
            bank.pcm_backing_bytes()?,
        )
    }
    /// Borrowed shape only. Inherited owners are independently established
    /// ceilings; no bank, capture clone, lease or decoded source is constructed.
    pub(crate) fn for_map_shape(
        snapshot: &ProjectSnapshot,
        map: &perty_project::sampling::SampleMap,
        profile: PcmPreparationProfile,
        entries: SamplerBankEntries,
        before: PreparedBytes,
        old_pcm: PreparedBytes,
    ) -> Result<Self> {
        let data = snapshot.document().data();
        let zones = SamplerBankEntries::new(map.zones().len());
        let bank_arrays = add(
            bytes::<PreparedSample>(entries)?,
            bytes::<(BankPcmKey, SampleRef)>(entries)?,
        )?;
        let mut arrays = bank_arrays;
        for term in [
            bytes::<(BankPcmKey, SampleRef)>(zones)?,
            bytes::<StagedPcm>(zones)?,
            bytes::<SampleZone>(zones)?,
            bytes::<PreparedSample>(zones)?,
        ] {
            arrays = add(arrays, term)?;
        }
        let mut new_pcm = PreparedBytes::NONE;
        let mut staging = PreparedBytes::NONE;
        let mut leases = PreparedBytes::NONE;
        for zone in map.zones() {
            // Invalid references retain their original zone-loop refusal point.
            let Some(sample) = data
                .sampling
                .samples()
                .iter()
                .find(|sample| sample.id() == zone.sample())
            else {
                continue;
            };
            let Ok(asset) = snapshot
                .assets()
                .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
            else {
                continue;
            };
            let Some(shape) = asset.pcm_shape() else {
                continue;
            };
            let geometry = source_geometry(shape, zone.settings().region(), profile)?;
            let count = geometry
                .frames()
                .as_usize()
                .checked_mul(
                    usize::try_from(shape.channels().as_u32())
                        .map_err(|_| BridgeError::Layout("PCM channels"))?,
                )
                .ok_or(BridgeError::Layout("PCM scalar count"))?;
            let pcm = PreparedSampleStorageQuote::for_values(SampleValueCount::new(count))?;
            new_pcm = add(new_pcm, pcm.retained_backing_bound())?;
            let mut scratch = pcm.staging_backing_bound();
            if shape.rate().as_device_rate() != profile.rate() {
                let derived =
                    PcmPreparationQuote::for_source(shape, geometry.source_region(), profile)?;
                scratch = add(
                    scratch,
                    PreparedBytes::measured(derived.storage_bytes().as_u64()),
                )?;
            }
            staging = staging.max(scratch);
            leases = add(leases, lease_bytes(asset)?)?;
        }
        // Candidate handles independently retain all old PCM even where Arc shares allocation.
        let mut construction = add(add(before, arrays)?, old_pcm)?;
        for term in [new_pcm, staging, leases] {
            construction = add(construction, term)?;
        }
        let retained = add(
            add(add(bank_arrays, old_pcm)?, new_pcm)?,
            bytes::<SampleZone>(zones)?,
        )?;
        Ok(Self {
            bank: entries,
            zones,
            before,
            arrays,
            leases,
            new_pcm,
            staging,
            construction,
            retained,
        })
    }
    pub const fn bank_entries(self) -> SamplerBankEntries {
        self.bank
    }
    pub const fn zone_entries(self) -> SamplerBankEntries {
        self.zones
    }
    pub const fn inherited_bank_backing(self) -> PreparedBytes {
        self.before
    }
    pub const fn array_backing_bound(self) -> PreparedBytes {
        self.arrays
    }
    pub const fn source_lease_backing_bound(self) -> PreparedBytes {
        self.leases
    }
    pub const fn new_pcm_backing_bound(self) -> PreparedBytes {
        self.new_pcm
    }
    pub const fn scalar_staging_backing_bound(self) -> PreparedBytes {
        self.staging
    }
    /// Includes inherited bank, candidate shared-handle and source-lease logical charges.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Bank plus returned map; captured snapshot/inline headers and later copies are separate.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
}

/// All authored sampler candidates; inactive or repeated references overcharge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SamplerProgramStorageQuote {
    construction: PreparedBytes,
    pcm: PreparedBytes,
}
impl SamplerProgramStorageQuote {
    pub fn for_nodes(
        snapshot: &ProjectSnapshot,
        nodes: &[perty_project::graph::GraphNode],
        profile: PcmPreparationProfile,
    ) -> Result<Self> {
        let data = snapshot.document().data();
        let mut entries = 0usize;
        for node in nodes {
            if let perty_project::graph::NodeDefinition::Sampler(node) = &node.definition
                && let Some(map) = data.sampling.maps().iter().find(|map| map.id() == node.map)
            {
                entries = entries
                    .checked_add(map.zones().len())
                    .ok_or(BridgeError::Layout("program bank entries"))?;
            }
        }
        let entries = SamplerBankEntries::new(entries.max(data.sampling.samples().len()));
        let mut pcm = PreparedBytes::NONE;
        for node in nodes {
            if let perty_project::graph::NodeDefinition::Sampler(node) = &node.definition
                && let Some(map) = data.sampling.maps().iter().find(|map| map.id() == node.map)
            {
                pcm = add(
                    pcm,
                    SamplerBankStorageQuote::for_map_shape(
                        snapshot,
                        map,
                        profile,
                        entries,
                        PreparedBytes::NONE,
                        PreparedBytes::NONE,
                    )?
                    .new_pcm_backing_bound(),
                )?;
            }
        }
        let bank = add(
            add(
                bytes::<PreparedSample>(entries)?,
                bytes::<(BankPcmKey, SampleRef)>(entries)?,
            )?,
            pcm,
        )?;
        let mut construction = PreparedBytes::NONE;
        for node in nodes {
            if let perty_project::graph::NodeDefinition::Sampler(node) = &node.definition
                && let Some(map) = data.sampling.maps().iter().find(|map| map.id() == node.map)
            {
                construction = add(
                    construction,
                    SamplerBankStorageQuote::for_map_shape(
                        snapshot, map, profile, entries, bank, pcm,
                    )?
                    .construction_backing_bound(),
                )?;
            }
        }
        Ok(Self { construction, pcm })
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// One whole decoded PCM view; callers charge each additional IR/plan view.
    pub const fn pcm_backing_bound(self) -> PreparedBytes {
        self.pcm
    }
}
pub(super) fn bytes<T>(entries: SamplerBankEntries) -> Result<PreparedBytes> {
    let layout =
        Layout::array::<T>(entries.get()).map_err(|_| BridgeError::Layout("bank array"))?;
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| BridgeError::Layout("bank array"))
}
pub(super) fn add(a: PreparedBytes, b: PreparedBytes) -> Result<PreparedBytes> {
    a.get()
        .checked_add(b.get())
        .map(PreparedBytes::measured)
        .ok_or(BridgeError::Layout("bank bytes"))
}
fn lease_bytes(asset: &CanonicalAsset) -> Result<PreparedBytes> {
    let arc = Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<CanonicalAsset>())
        .map_err(|_| BridgeError::Layout("source lease"))?
        .0
        .pad_to_align()
        .size();
    arc.checked_add(asset.bytes().len())
        .and_then(|n| u64::try_from(n).ok())
        .map(PreparedBytes::measured)
        .ok_or(BridgeError::Layout("source lease"))
}
pub(super) fn reserve<T>(entries: SamplerBankEntries, what: &'static str) -> Result<Vec<T>> {
    reserve_with(entries, what, |out, count| out.try_reserve_exact(count))
}
pub(super) fn reserve_with<T>(
    entries: SamplerBankEntries,
    what: &'static str,
    allocate: impl FnOnce(
        &mut Vec<T>,
        usize,
    ) -> std::result::Result<(), std::collections::TryReserveError>,
) -> Result<Vec<T>> {
    let _layout = bytes::<T>(entries)?;
    #[cfg(test)]
    if entries.get() > 0 && faults::refuse() {
        return Err(BridgeError::Allocation {
            what,
            source: faults::allocation_error(),
        });
    }
    let mut out = Vec::new();
    allocate(&mut out, entries.get()).map_err(|source| BridgeError::Allocation { what, source })?;
    if !out.is_empty() || (size_of::<T>() != 0 && out.capacity() != entries.get()) {
        return Err(BridgeError::Capacity(what));
    }
    Ok(out)
}
pub(super) fn push<T>(out: &mut Vec<T>, value: T, what: &'static str) -> Result<()> {
    if out.len() == out.capacity() {
        return Err(BridgeError::Capacity(what));
    }
    out.push(value);
    Ok(())
}
pub(super) fn get(out: &[(BankPcmKey, SampleRef)], id: BankPcmKey) -> Option<SampleRef> {
    out.binary_search_by(|(key, _)| key.compare(id))
        .ok()
        .and_then(|i| out.get(i))
        .map(|(_, r)| *r)
}
pub(super) fn insert(
    out: &mut Vec<(BankPcmKey, SampleRef)>,
    id: BankPcmKey,
    value: SampleRef,
    what: &'static str,
) -> Result<()> {
    match out.binary_search_by(|(key, _)| key.compare(id)) {
        Ok(i) => {
            let Some((_, old)) = out.get_mut(i) else {
                return Err(BridgeError::Capacity(what));
            };
            *old = value;
        }
        Err(i) => {
            if out.len() == out.capacity() {
                return Err(BridgeError::Capacity(what));
            }
            out.insert(i, (id, value));
        }
    }
    Ok(())
}
#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const{Cell::new(None)};}
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|v| match v.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                v.set(Some(n - 1));
                false
            }
        })
    }
    pub(super) fn allocation_error() -> std::collections::TryReserveError {
        Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err()
    }
    pub(in super::super) fn after<T>(n: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some(n))));
        let out = body();
        drop(reset);
        out
    }
}
