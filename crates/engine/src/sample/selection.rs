//! Standalone, explicitly named FirstMatch selection preparation.
//!
//! The standalone selector owns Core zone values and exact float-domain selection
//! runs. Explicit FirstMatch sampler admission composes it with resolved map storage. Limits bound logical work
//! and requested/returned vector layouts, not allocator metadata or wall time.
use super::{SampleMap, SampleZone};
use crate::quantities::{MidiNote, PreparedBytes, SamplerSelectionWork, SamplerZoneCount};
use thiserror::Error;
const KEYS: usize = 128;
const ONE_CODE: u32 = 1.0_f32.to_bits();

/// Selection failures, including internal storage/foreign-owner faults distinct from no-match.
#[derive(Debug, Error)]
pub enum SelectionError {
    #[error("selector limits must be positive")]
    ZeroLimit,
    #[error("selector size arithmetic cannot be represented")]
    SizeOverflow,
    #[error("selector needs {required}, exceeding {limit}")]
    ZoneLimit {
        required: SamplerZoneCount,
        limit: SamplerZoneCount,
    },
    #[error("selector needs {required}, exceeding {limit}")]
    WorkLimit {
        required: SamplerSelectionWork,
        limit: SamplerSelectionWork,
    },
    #[error("selector retained layout needs {required}, exceeding {limit}")]
    PreparedLimit {
        required: PreparedBytes,
        limit: PreparedBytes,
    },
    #[error("selector construction used {used}, beyond its preflight bound {bound}")]
    WorkInvariant {
        used: SamplerSelectionWork,
        bound: SamplerSelectionWork,
    },
    #[error("selector scratch layout needs {required}, exceeding {limit}")]
    ScratchLimit {
        required: PreparedBytes,
        limit: PreparedBytes,
    },
    #[error("selector storage invariant was violated")]
    InvalidStorage,
    #[error("selection belongs to another selector")]
    ForeignSelector,
}
/// Explicit caller-owned limits, not a renderer profile certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SelectionLimits {
    zones: SamplerZoneCount,
    work: SamplerSelectionWork,
    scratch: PreparedBytes,
    prepared: PreparedBytes,
}
impl SelectionLimits {
    /// Construct positive capacities; measurements of zero cannot masquerade as limits.
    /// # Errors
    /// Refuses any zero capacity.
    pub fn new(
        zones: SamplerZoneCount,
        work: SamplerSelectionWork,
        scratch: PreparedBytes,
        prepared: PreparedBytes,
    ) -> Result<Self, SelectionError> {
        if zones.get() == 0 || work.get() == 0 || scratch.get() == 0 || prepared.get() == 0 {
            return Err(SelectionError::ZeroLimit);
        }
        Ok(Self {
            zones,
            work,
            scratch,
            prepared,
        })
    }
    pub(crate) fn admit(self, requirements: SelectionRequirements) -> Result<(), SelectionError> {
        if requirements.zones > self.zones {
            return Err(SelectionError::ZoneLimit {
                required: requirements.zones,
                limit: self.zones,
            });
        }
        if requirements.work > self.work {
            return Err(SelectionError::WorkLimit {
                required: requirements.work,
                limit: self.work,
            });
        }
        self.admit_bytes(requirements.prepared, requirements.scratch)
    }
    pub const fn zones(self) -> SamplerZoneCount {
        self.zones
    }
    pub const fn work(self) -> SamplerSelectionWork {
        self.work
    }
    pub const fn scratch(self) -> PreparedBytes {
        self.scratch
    }
    pub const fn prepared(self) -> PreparedBytes {
        self.prepared
    }
    fn admit_bytes(
        self,
        prepared: PreparedBytes,
        scratch: PreparedBytes,
    ) -> Result<(), SelectionError> {
        if prepared > self.prepared {
            return Err(SelectionError::PreparedLimit {
                required: prepared,
                limit: self.prepared,
            });
        }
        if scratch > self.scratch {
            return Err(SelectionError::ScratchLimit {
                required: scratch,
                limit: self.scratch,
            });
        }
        Ok(())
    }
}
/// Conservative preflight layouts/work before any reservation.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct SelectionRequirements {
    zones: SamplerZoneCount,
    work: SamplerSelectionWork,
    scratch: PreparedBytes,
    prepared: PreparedBytes,
}
fn add(a: u64, b: u64) -> Result<u64, SelectionError> {
    a.checked_add(b).ok_or(SelectionError::SizeOverflow)
}
fn mul(a: u64, b: u64) -> Result<u64, SelectionError> {
    a.checked_mul(b).ok_or(SelectionError::SizeOverflow)
}
fn bytes<T>(count: usize) -> Result<u64, SelectionError> {
    mul(
        u64::try_from(count).map_err(|_| SelectionError::SizeOverflow)?,
        u64::try_from(size_of::<T>()).map_err(|_| SelectionError::SizeOverflow)?,
    )
}
impl SelectionRequirements {
    /// Size a source map without allocating. All variable construction loops are bounded.
    /// # Errors
    /// Refuses count, byte, work or platform-size overflow.
    pub fn for_map(map: &SampleMap) -> Result<Self, SelectionError> {
        Self::for_count(map.zones().len())
    }
    /// Preflight a validated zone count before constructing a source-zone vector.
    /// This is the same logical layout/work bound as `for_map`.
    /// # Errors
    /// Refuses count, byte, work or platform-size overflow.
    pub fn for_zone_count(zones: SamplerZoneCount) -> Result<Self, SelectionError> {
        Self::for_count(usize::try_from(zones.get()).map_err(|_| SelectionError::SizeOverflow)?)
    }
    fn for_count(count: usize) -> Result<Self, SelectionError> {
        let zones = SamplerZoneCount::measured(
            u32::try_from(count).map_err(|_| SelectionError::SizeOverflow)?,
        );
        let n = u64::from(zones.get());
        let b = add(mul(2, n)?, 2)?;
        let runs = mul(128, b - 1)?;
        u32::try_from(runs).map_err(|_| SelectionError::SizeOverflow)?;
        let runs = usize::try_from(runs).map_err(|_| SelectionError::SizeOverflow)?;
        let boundaries = usize::try_from(b).map_err(|_| SelectionError::SizeOverflow)?;
        let sort = add(mul(b, b - 1)? / 2, b)?;
        let per_key = add(add(4, mul(3, n)?)?, add(sort, mul(b - 1, add(n, 2)?)?)?)?;
        let work = SamplerSelectionWork::measured(add(n, mul(128, per_key)?)?);
        let prepared = PreparedBytes::measured(add(
            bytes::<FirstMatchSelector>(1)?,
            add(bytes::<SampleZone>(count)?, bytes::<VelocityRun>(runs)?)?,
        )?);
        let scratch =
            PreparedBytes::measured(add(bytes::<Vec<u32>>(1)?, bytes::<u32>(boundaries)?)?);
        Ok(Self {
            zones,
            work,
            scratch,
            prepared,
        })
    }
    pub const fn zones(self) -> SamplerZoneCount {
        self.zones
    }
    pub const fn work(self) -> SamplerSelectionWork {
        self.work
    }
    pub const fn scratch(self) -> PreparedBytes {
        self.scratch
    }
    pub const fn prepared(self) -> PreparedBytes {
        self.prepared
    }
    /// Full retained map layout: selector, resolved zones and map header.
    /// Shared ownership control blocks and allocator metadata are excluded.
    /// # Errors
    /// Refuses byte or platform-size overflow before preparation.
    pub fn prepared_map_bytes(self) -> Result<PreparedBytes, SelectionError> {
        let zones = usize::try_from(self.zones.get()).map_err(|_| SelectionError::SizeOverflow)?;
        Ok(PreparedBytes::measured(add(
            self.prepared.get(),
            add(
                bytes::<super::prepared::PreparedSamplerMap>(1)?,
                bytes::<super::prepared::PreparedSamplerZone>(zones)?,
            )?,
        )?))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
struct VelocityCode(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) struct ZoneOrdinal(u32);
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
struct RunOffset(u32);
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
struct RunCount(u32);
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
struct RowRange {
    start: RunOffset,
    count: RunCount,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VelocityRun {
    last: VelocityCode,
    zone: Option<ZoneOrdinal>,
}
struct Work {
    used: u64,
    bound: SamplerSelectionWork,
}
impl Work {
    fn step(&mut self) -> Result<(), SelectionError> {
        self.used = add(self.used, 1)?;
        if self.used > self.bound.get() {
            return Err(SelectionError::WorkInvariant {
                used: SamplerSelectionWork::measured(self.used),
                bound: self.bound,
            });
        }
        Ok(())
    }
}
/// Immutable prepared index. It is not an admitted sampler or a cursor for a voice.
#[derive(Debug, PartialEq)]
#[must_use]
pub struct FirstMatchSelector {
    zones: Vec<SampleZone>,
    runs: Vec<VelocityRun>,
    rows: [RowRange; KEYS],
    prepared: PreparedBytes,
    scratch: PreparedBytes,
    work: SamplerSelectionWork,
}
/// Borrowed owner-bound result; no public free local ordinal or serialization.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct SelectedZone<'a> {
    owner: &'a FirstMatchSelector,
    zone: ZoneOrdinal,
}
impl FirstMatchSelector {
    /// Prepare on the control thread, within explicit limits.
    /// # Errors
    /// Refuses limits, overflow or internal invariants.
    pub fn prepare(map: &SampleMap, limits: SelectionLimits) -> Result<Self, SelectionError> {
        let requirements = SelectionRequirements::for_map(map)?;
        limits.admit(requirements)?;
        let mut zones = Vec::with_capacity(map.zones().len());
        let mut runs = Vec::new();
        let mut boundaries = Vec::new();
        let mut work = Work {
            used: 0,
            bound: requirements.work,
        };
        for zone in map.zones() {
            work.step()?;
            zones.push(*zone);
        }
        let mut rows = [RowRange::default(); KEYS];
        for raw in 0..128_u8 {
            let key = MidiNote::new(raw).map_err(|_| SelectionError::InvalidStorage)?;
            let start = runs.len();
            build_row(&zones, key, &mut boundaries, &mut runs, start, &mut work)?;
            work.step()?;
            let row = rows
                .get_mut(usize::from(raw))
                .ok_or(SelectionError::InvalidStorage)?;
            *row = RowRange {
                start: RunOffset(u32::try_from(start).map_err(|_| SelectionError::SizeOverflow)?),
                count: RunCount(
                    u32::try_from(runs.len() - start).map_err(|_| SelectionError::SizeOverflow)?,
                ),
            };
        }
        Ok(Self {
            zones,
            runs,
            rows,
            prepared: requirements.prepared,
            scratch: requirements.scratch,
            work: SamplerSelectionWork::measured(work.used),
        })
    }
    /// Upper bound on the retained logical layout.
    pub const fn prepared_bytes(&self) -> PreparedBytes {
        self.prepared
    }
    /// Upper bound on the temporary boundary layout.
    pub const fn scratch_bytes(&self) -> PreparedBytes {
        self.scratch
    }
    pub const fn preparation_work(&self) -> SamplerSelectionWork {
        self.work
    }
}
fn build_row(
    zones: &[SampleZone],
    key: MidiNote,
    boundaries: &mut Vec<u32>,
    runs: &mut Vec<VelocityRun>,
    start: usize,
    work: &mut Work,
) -> Result<(), SelectionError> {
    work.step()?;
    boundaries.clear();
    work.step()?;
    boundaries.push(0);
    work.step()?;
    boundaries.push(ONE_CODE + 1);
    for zone in zones {
        work.step()?;
        if zone.keys.holds(key) {
            work.step()?;
            boundaries.push(VelocityCode::of(zone.velocities.low).0);
            work.step()?;
            boundaries.push(
                add(u64::from(VelocityCode::of(zone.velocities.high).0), 1)?
                    .try_into()
                    .map_err(|_| SelectionError::SizeOverflow)?,
            );
        }
    }
    sort_boundaries(boundaries, work)?;
    for pair in boundaries.windows(2) {
        work.step()?;
        let (Some(&first), Some(&next)) = (pair.first(), pair.get(1)) else {
            return Err(SelectionError::InvalidStorage);
        };
        if first == next {
            continue;
        }
        let last = next.checked_sub(1).ok_or(SelectionError::InvalidStorage)?;
        let mut chosen = None;
        for (position, zone) in zones.iter().enumerate() {
            work.step()?;
            if zone.keys.holds(key)
                && first >= VelocityCode::of(zone.velocities.low).0
                && first <= VelocityCode::of(zone.velocities.high).0
            {
                chosen = Some(ZoneOrdinal(
                    u32::try_from(position).map_err(|_| SelectionError::SizeOverflow)?,
                ));
                break;
            }
        }
        work.step()?;
        if runs.len() > start
            && let Some(previous) = runs.last_mut()
            && previous.zone == chosen
        {
            previous.last = VelocityCode(last);
        } else {
            runs.push(VelocityRun {
                last: VelocityCode(last),
                zone: chosen,
            });
        }
    }
    Ok(())
}
fn sort_boundaries(values: &mut [u32], work: &mut Work) -> Result<(), SelectionError> {
    for position in 0..values.len() {
        let mut minimum = position;
        for candidate in position + 1..values.len() {
            work.step()?;
            let candidate_value = values
                .get(candidate)
                .ok_or(SelectionError::InvalidStorage)?;
            let minimum_value = values.get(minimum).ok_or(SelectionError::InvalidStorage)?;
            if candidate_value < minimum_value {
                minimum = candidate;
            }
        }
        work.step()?;
        // Both indices originate in 0..len; this cannot panic.
        values.swap(position, minimum);
    }
    Ok(())
}
#[cfg(test)]
mod tests;

mod hot;
