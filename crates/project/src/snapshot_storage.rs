//! Requested allocation backing reachable from a canonical snapshot.
//!
//! Counts retained capacities, not serialized length or allocator usable size.
//! Allocator metadata, size-class slack and stack storage are excluded. Arc
//! layout follows the supported-build model witnessed by the allocation tests;
//! it is not a portable standard-library layout guarantee. A new toolchain or
//! target must pass those witnesses before using this quote for admission.
use std::{
    alloc::Layout,
    sync::{Arc, atomic::AtomicUsize},
};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct SnapshotStorageBytes(u64);
impl SnapshotStorageBytes {
    pub const NONE: Self = Self(0);
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    pub(crate) fn add(self, other: Self) -> Result<Self, SnapshotStorageError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(SnapshotStorageError)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("snapshot storage arithmetic or allocation layout overflowed")]
pub struct SnapshotStorageError;

pub(crate) fn bytes<T>(count: usize) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
    let layout = Layout::array::<T>(count).map_err(|_| SnapshotStorageError)?;
    u64::try_from(layout.size())
        .map(SnapshotStorageBytes)
        .map_err(|_| SnapshotStorageError)
}
pub(crate) fn arc_body<T>() -> Result<SnapshotStorageBytes, SnapshotStorageError> {
    let layout = Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<T>())
        .map_err(|_| SnapshotStorageError)?
        .0
        .pad_to_align();
    u64::try_from(layout.size())
        .map(SnapshotStorageBytes)
        .map_err(|_| SnapshotStorageError)
}
/// Heap descendants only: a parent's allocation already pays the inline value.
pub(crate) trait HeapBacking {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError>;
}
impl HeapBacking for String {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        bytes::<u8>(self.capacity())
    }
}
impl<T: HeapBacking> HeapBacking for Vec<T> {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        self.as_slice()
            .heap_backing()?
            .add(bytes::<T>(self.capacity())?)
    }
}
impl<T: HeapBacking> HeapBacking for [T] {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        let mut total = SnapshotStorageBytes::NONE;
        for item in self {
            total = total.add(item.heap_backing()?)?;
        }
        Ok(total)
    }
}
impl<T: HeapBacking, const N: usize> HeapBacking for [T; N] {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        self.as_slice().heap_backing()
    }
}
impl<T: HeapBacking> HeapBacking for Option<T> {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        match self {
            Some(value) => value.heap_backing(),
            None => Ok(SnapshotStorageBytes::NONE),
        }
    }
}
impl<T: HeapBacking> HeapBacking for Box<T> {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        self.as_ref().heap_backing()?.add(bytes::<T>(1)?)
    }
}
impl<T: HeapBacking> HeapBacking for Box<[T]> {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        self.as_ref().heap_backing()?.add(bytes::<T>(self.len())?)
    }
}
impl<T: HeapBacking> HeapBacking for Arc<T> {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        // No sharing credit: each pin pays the complete reachable allocation.
        self.as_ref().heap_backing()?.add(arc_body::<T>()?)
    }
}
impl<A: HeapBacking, B: HeapBacking> HeapBacking for (A, B) {
    fn heap_backing(&self) -> Result<SnapshotStorageBytes, SnapshotStorageError> {
        self.0.heap_backing()?.add(self.1.heap_backing()?)
    }
}

macro_rules! scalar {
    ($($ty:ty),+ $(,)?) => {$(
        impl $crate::snapshot_storage::HeapBacking for $ty {
            fn heap_backing(&self) -> Result<$crate::snapshot_storage::SnapshotStorageBytes,
                $crate::snapshot_storage::SnapshotStorageError> {
                fn require_copy<T: Copy>(_: &T) {}
                require_copy(self);
                Ok($crate::snapshot_storage::SnapshotStorageBytes::NONE)
            }
        }
    )+};
}
pub(crate) use scalar;
macro_rules! fields {
    ($ty:ident { $($field:ident),* $(,)? }) => {
        impl $crate::snapshot_storage::HeapBacking for $ty {
            fn heap_backing(&self) -> Result<$crate::snapshot_storage::SnapshotStorageBytes,
                $crate::snapshot_storage::SnapshotStorageError> {
                let Self { $($field),* } = self;
                let mut total = $crate::snapshot_storage::SnapshotStorageBytes::NONE;
                $(total = total.add($field.heap_backing()?)?;)*
                Ok(total)
            }
        }
    };
}
pub(crate) use fields;
macro_rules! tuple {
    ($ty:ident) => {
        impl $crate::snapshot_storage::HeapBacking for $ty {
            fn heap_backing(
                &self,
            ) -> Result<
                $crate::snapshot_storage::SnapshotStorageBytes,
                $crate::snapshot_storage::SnapshotStorageError,
            > {
                let Self(value) = self;
                value.heap_backing()
            }
        }
    };
}
pub(crate) use tuple;
scalar!(
    (),
    bool,
    u8,
    u16,
    u32,
    u64,
    usize,
    i8,
    i16,
    i32,
    i64,
    f32,
    f64,
    std::num::NonZeroU8,
    std::num::NonZeroU16,
    std::num::NonZeroU32,
    std::num::NonZeroU64
);

scalar!(
    perty_core::MidiNote,
    perty_core::MidiCcNumber,
    crate::choices::Waveform,
    crate::choices::FmMode,
    crate::choices::AntiAliasMode,
    crate::choices::SamplerPlayMode,
    crate::choices::PlayDirection,
    crate::choices::DelayMode,
    crate::choices::ReverseGateMode,
    crate::choices::ReverseGateTrigger,
    crate::choices::SubOscWaveform,
    crate::choices::SubOscOctave,
    crate::choices::MechanicalNoiseType,
    crate::choices::ChaoticSystem,
    crate::choices::EasingCurve,
    crate::choices::FftSizeOption,
    crate::choices::GrainSource,
    crate::choices::GrainWindow,
    crate::choices::ImpulseResponse,
    crate::choices::KineticLoopMode,
    crate::choices::MathAlgo,
    crate::choices::Polarity,
    crate::choices::SidClock,
    crate::choices::SidModel,
    crate::choices::SidQuality,
    crate::choices::TuringScale,
    crate::choices::WaveshaperCurve,
    crate::choices::DistortionMode,
    crate::choices::FilterMode,
    crate::choices::FilterModel,
    crate::choices::LfoWaveform,
    crate::choices::MacroSource,
    crate::choices::NoiseType,
    crate::choices::ModMatrixGridSize,
    crate::choices::WavetableSelect,
    crate::note_grid::DelayRepeatRequest,
    crate::note_grid::DelayTickRequest,
    crate::note_grid::NoteDelayVersion
);

#[cfg(test)]
mod tests;
