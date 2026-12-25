//! Cold host queue prices. A declared allowance is not a host ledger reservation.
use super::{MixedTransferPlaces, MixedTransferQueue};
use crate::quantities::PreparedBytes;
use std::{alloc::Layout, sync::atomic::AtomicUsize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MixedTransferQueueStorageError {
    #[error("host queue requires positive capacity and nonzero-sized packets")]
    EmptyLayout,
    #[error("host queue backing or index layout overflows")]
    Layout,
    #[error("host queue data allocation refused")]
    Allocation,
    #[error("host queue allowance {available:?} is below {required:?}")]
    Allowance {
        required: PreparedBytes,
        available: PreparedBytes,
    },
    #[error("host queue capacity {actual} differs from quoted {expected}")]
    Capacity {
        expected: MixedTransferPlaces,
        actual: MixedTransferPlaces,
    },
    #[error("host queue is not empty: {occupied}")]
    Occupied { occupied: MixedTransferPlaces },
    #[error("host queue {owner} backing {actual:?} exceeds quoted {expected:?}")]
    Backing {
        owner: &'static str,
        expected: PreparedBytes,
        actual: PreparedBytes,
    },
}

/// An adapter's observation of actual capacity and its full retained backing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct MixedTransferQueueBacking {
    places: MixedTransferPlaces,
    bytes: PreparedBytes,
}
impl MixedTransferQueueBacking {
    pub const fn measured(places: MixedTransferPlaces, bytes: PreparedBytes) -> Self {
        Self { places, bytes }
    }
    pub const fn places(self) -> MixedTransferPlaces {
        self.places
    }
    pub const fn backing_bytes(self) -> PreparedBytes {
        self.bytes
    }
}

/// One contiguous array and a shared body, with full fees for both endpoint views.
/// This quotes the supported Rust layout model, not allocator bookkeeping or RSS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct MixedTransferQueueStorageQuote {
    places: MixedTransferPlaces,
    unsplit: PreparedBytes,
    producer: PreparedBytes,
    consumer: PreparedBytes,
    retained: PreparedBytes,
    construction: PreparedBytes,
}
type Refused = MixedTransferQueueStorageError;
fn bytes(layout: Layout) -> Result<PreparedBytes, Refused> {
    u64::try_from(layout.size())
        .map(PreparedBytes::measured)
        .map_err(|_| Refused::Layout)
}
fn add(a: PreparedBytes, b: PreparedBytes) -> Result<PreparedBytes, Refused> {
    a.get()
        .checked_add(b.get())
        .map(PreparedBytes::measured)
        .ok_or(Refused::Layout)
}
impl MixedTransferQueueStorageQuote {
    /// Pure sizing for an adapter with array `[T]`, inline queue `Q`, shared
    /// `Arc<B>` and inline endpoints `P`/`C`. Adapters must verify this model
    /// against actual preparation and split allocations on their supported build.
    pub fn for_arc_array<T, B, Q, P, C>(places: MixedTransferPlaces) -> Result<Self, Refused> {
        if places.get() == 0 || size_of::<T>() == 0 {
            return Err(Refused::EmptyLayout);
        }
        let _indices = places.get().checked_mul(2).ok_or(Refused::Layout)?;
        let array = bytes(Layout::array::<T>(places.get()).map_err(|_| Refused::Layout)?)?;
        let body = bytes(
            Layout::new::<[AtomicUsize; 2]>()
                .extend(Layout::new::<B>())
                .map_err(|_| Refused::Layout)?
                .0
                .pad_to_align(),
        )?;
        let unsplit = add(array, bytes(Layout::new::<Q>())?)?;
        let view = add(array, body)?;
        let producer = add(view, bytes(Layout::new::<P>())?)?;
        let consumer = add(view, bytes(Layout::new::<C>())?)?;
        let retained = add(producer, consumer)?;
        Ok(Self {
            places,
            unsplit,
            producer,
            consumer,
            retained,
            construction: add(unsplit, retained)?,
        })
    }
    pub const fn places(self) -> MixedTransferPlaces {
        self.places
    }
    pub const fn unsplit_backing_bound(self) -> PreparedBytes {
        self.unsplit
    }
    pub const fn producer_view_backing_bound(self) -> PreparedBytes {
        self.producer
    }
    pub const fn consumer_view_backing_bound(self) -> PreparedBytes {
        self.consumer
    }
    pub const fn retained_split_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    pub fn check_allowance(self, available: PreparedBytes) -> Result<(), Refused> {
        if available < self.construction {
            return Err(Refused::Allowance {
                required: self.construction,
                available,
            });
        }
        Ok(())
    }
    fn check(
        self,
        observed: MixedTransferQueueBacking,
        expected: PreparedBytes,
        owner: &'static str,
    ) -> Result<(), Refused> {
        if observed.places != self.places {
            return Err(Refused::Capacity {
                expected: self.places,
                actual: observed.places,
            });
        }
        if observed.bytes > expected {
            return Err(Refused::Backing {
                owner,
                expected,
                actual: observed.bytes,
            });
        }
        Ok(())
    }
    /// Borrowed pre-split validation. A refusal consumes neither queue nor input.
    pub fn validate_unsplit<T, Q: MixedTransferBudgetQueue<T>>(
        self,
        queue: &Q,
    ) -> Result<(), Refused> {
        if queue.capacity() != self.places {
            return Err(Refused::Capacity {
                expected: self.places,
                actual: queue.capacity(),
            });
        }
        if queue.occupied() != MixedTransferPlaces::NONE {
            return Err(Refused::Occupied {
                occupied: queue.occupied(),
            });
        }
        self.check(queue.unsplit_backing()?, self.unsplit, "unsplit")
    }
    /// Both endpoints remain owned by the caller on refusal. This cannot restore
    /// an unsplit input or undo a transfer already armed by the caller.
    pub fn validate_split<T, Q: MixedTransferBudgetQueue<T>>(
        self,
        producer: &Q::Producer,
        consumer: &Q::Consumer,
    ) -> Result<(), Refused> {
        self.check(Q::producer_backing(producer)?, self.producer, "producer")?;
        self.check(Q::consumer_backing(consumer)?, self.consumer, "consumer")
    }
}

/// Additional cold accounting capability for genuinely fixed host adapters.
/// No default qualifies an arbitrary `MixedTransferQueue`. The host obtains and
/// retains actual credit before calling `prepare`; the declared byte allowance
/// itself is not proof of a ledger loan. Inline parent ports and all other
/// bridge/transfer/retirement owners require their own quotes and custody.
pub trait MixedTransferBudgetQueue<T>: MixedTransferQueue<T> {
    fn storage_quote(
        places: MixedTransferPlaces,
    ) -> Result<MixedTransferQueueStorageQuote, Refused>;
    fn prepare(places: MixedTransferPlaces, allowance: PreparedBytes) -> Result<Self, Refused>;
    fn unsplit_backing(&self) -> Result<MixedTransferQueueBacking, Refused>;
    fn producer_backing(producer: &Self::Producer) -> Result<MixedTransferQueueBacking, Refused>;
    fn consumer_backing(consumer: &Self::Consumer) -> Result<MixedTransferQueueBacking, Refused>;
}
