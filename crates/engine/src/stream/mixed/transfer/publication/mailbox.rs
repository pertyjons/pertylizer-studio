//! A single-writer latest complete publication with bounded single-attempt reads.
//! Every payload field is atomic; there is no data race, unsafe access, spinning or
//! callback reclamation. SeqCst gives one total order for both validation stamps and
//! payload fields: equal even stamps therefore enclose one complete publication.
use super::*;
use thiserror::Error;
mod hot;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy)]
struct PublicationVersion(u64);
#[derive(Debug)]
struct Shared {
    root: MixedPublicationOwner,
    sources: [ConnectionGeneration; 2],
    version: AtomicU64,
    binding: AtomicU64,
    successor: AtomicU64,
    boundary: AtomicU64,
    sound: AtomicU64,
    raw: AtomicU64,
    raw_interrupted: AtomicU64,
}
/// Unique control-side writer. It replaces the latest value without waiting for
/// audio to consume the preceding one. Allocate and destroy both halves off audio.
#[derive(Debug)]
#[must_use]
pub struct MixedPublicationSender {
    shared: Arc<Shared>,
    version: PublicationVersion,
}
/// Audio-owned reader. A colliding writer yields no update, leaving the caller's
/// previous complete proof intact. Each call executes at most eight atomic loads.
#[derive(Debug)]
#[must_use]
pub struct MixedPublicationReceiver {
    shared: Arc<Shared>,
    seen: PublicationVersion,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum MixedPublicationPublishError {
    #[error("publication mailbox belongs to another bridge or raw sources")]
    Foreign,
    #[error("publication mailbox version space exhausted")]
    Exhausted,
}
impl MixedPublicationSender {
    pub(in super::super) fn new(
        root: MixedTransferBinding,
        sources: [ConnectionGeneration; 2],
    ) -> (Self, MixedPublicationReceiver) {
        let shared = Arc::new(Shared {
            root: MixedPublicationOwner::of(root),
            sources,
            version: AtomicU64::new(0),
            binding: AtomicU64::new(0),
            successor: AtomicU64::new(0),
            boundary: AtomicU64::new(0),
            sound: AtomicU64::new(0),
            raw: AtomicU64::new(0),
            raw_interrupted: AtomicU64::new(0),
        });
        (
            Self {
                shared: Arc::clone(&shared),
                version: PublicationVersion(0),
            },
            MixedPublicationReceiver {
                shared,
                seen: PublicationVersion(0),
            },
        )
    }
    /// Replace the complete pair after all covered FIFO pushes have succeeded.
    ///
    /// # Errors
    /// Foreign bridge/source bindings or version exhaustion; nothing is overwritten.
    pub fn publish(
        &mut self,
        sound: MixedPublication,
        raw: MixedRawPublication,
    ) -> Result<(), MixedPublicationPublishError> {
        if sound.root != self.shared.root
            || sound.sources != self.shared.sources
            || raw.sources() != self.shared.sources
        {
            return Err(MixedPublicationPublishError::Foreign);
        }
        let next = self
            .version
            .0
            .checked_add(2)
            .ok_or(MixedPublicationPublishError::Exhausted)?;
        self.shared
            .version
            .store(self.version.0 + 1, Ordering::SeqCst);
        self.shared.binding.store(sound.binding.0, Ordering::SeqCst);
        let (successor, boundary) = sound
            .successor
            .map_or((0, 0), |(owner, at)| (owner.0, at.as_u64()));
        self.shared.successor.store(successor, Ordering::SeqCst);
        self.shared.boundary.store(boundary, Ordering::SeqCst);
        self.shared
            .sound
            .store(sound.through.as_u64(), Ordering::SeqCst);
        self.shared
            .raw
            .store(raw.through().as_u64(), Ordering::SeqCst);
        self.shared
            .raw_interrupted
            .store(u64::from(raw.is_interrupted()), Ordering::SeqCst);
        self.shared.version.store(next, Ordering::SeqCst);
        self.version = PublicationVersion(next);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
