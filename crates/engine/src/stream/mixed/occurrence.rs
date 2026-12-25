//! Merger-minted handles for the private mixed owner's live occurrences.
//!
//! The off-thread merger names an occurrence when it stages the onset: a
//! [`LiveOccurrenceId`] is one bounded ledger cell and that cell's generation. Every
//! later command for the occurrence names the handle, so a release can travel in the
//! same command batch as its onset, before any onset result returns. The audio half
//! keeps a table of the same width mapping each handle to the identity it accepted
//! (`Sounding`) or to the first refusal of its onset (`Refused`, a tombstone). A
//! release ends a sounding occurrence or is consumed by its tombstone; either way audio
//! retires the cell and acknowledges the retirement in the release's result. The merger
//! reuses a cell only after collecting that acknowledgement, and both halves advance
//! the cell's generation at retirement, so a handle from a reaped cell never resolves.
//!
//! Each open handle owns one command-ring place reserved for its release.
//!
//! Sustain is scoped to one source's one channel. The audio half owns the pedal state
//! and decides, when it serves a key-up, whether the pedal holds the occurrence: a
//! held occurrence becomes `Sustained`, keeps its release hold and its cell, and spends
//! the key-up's ring place. Each effective pedal-down therefore reserves one ring place
//! for its own lift, and the lift ends every sustained member of its scope as one
//! release group, retiring their cells in its result. A sustained cell owns a release
//! hold rather than a ring place, so both tables are as wide as the ring plus the live
//! hold entitlement.
//!
//! Panic is a host command, not a source edge. The merger owns one command-ring place
//! for it outside the ordinary room and refuses a second Panic at the caller boundary
//! while the first is uncollected, including while audio holds it parked until the
//! quantum of its execution stamp opens. On audio it ends every sounding and sustained
//! live occurrence of every scope as one `Panic` release group: arm bounds the live hold
//! entitlement by one group, so the group is never split. A sustained occurrence's cell
//! retires with the Panic; a key-down occurrence's cell becomes a tombstone that
//! consumes and counts its later key-up. In the same quantum the compiled loop ends every
//! open compiled occurrence at the same sample. Panic leaves pedals, refusal tombstones
//! and the transport unchanged.
//!
//! A whole-owner reset ends the fading owner's live occurrences the same way, as one
//! `Reset` group stamped at the end of its fade: a sustained cell retires and a key-down
//! cell becomes a `Reset` tombstone. The fading owner serves no command after the reset
//! boundary, so the tombstone only classifies the cell for teardown.
//!
//! Bend is scoped like sustain. The audio half owns each scope's bend value; a bend
//! command names its scope, never a handle, and audio resolves its members: every
//! sounding and sustained occurrence of the scope, which arm bounds by one group.
//!
//! Bend entries are charged to a fixed budget `B` of bend credits in the same ingress
//! queue, withheld from ordinary traffic. The merger reserves credits before it mints a
//! command's identity: `H` for a bend, covering every possible member at service even if
//! membership grows after submission, and one for an onset whose scope reservation says
//! it may inherit a non-zero bend. Exhausted credits refuse the caller. Each accepted
//! bend appends one entry per member at its nominal stamp, and an onset on a bent scope
//! appends its inherited bend right after its note-on at the onset's stamp; no entry is
//! rewritten or coalesced, so every value applies at its own stamp and all members of a
//! scope carry the same value at every sample. Audio returns a command's unused credits
//! when it serves the command, and each written credit only when its entry drains,
//! through one lock-free counter. Retiring a note leaves its undrained entries and their
//! credits alone. A refused bend changes neither the scope's value nor any entry. Panic
//! and lifts leave the scope's value unchanged and need no credit.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use crate::quantities::MidiChannel;
use thiserror::Error;

use super::{MixedBendScopeCapacity, MixedIngressCommandId, MixedIngressQueueCount};
use crate::{
    identity::NoteIdentity,
    ingress::{IngressRefused, RELEASE_GROUP_CAPACITY},
    quantities::{Cents, EventCount},
    time::SampleTime,
};

mod hot;
mod storage;
#[cfg(test)]
mod storage_tests;
pub(super) use storage::MixedOccurrenceStorageQuote;

/// Bend credits audio hands back to the merger. Audio adds and the merger takes, with
/// no lock, no allocation and no queue: the value never exceeds the budget `B`, because
/// every credit is held by exactly one of the merger, an unserved command, an undrained
/// entry or this counter.
#[derive(Clone, Debug)]
#[must_use]
pub(super) struct MixedBendCreditReturn(Arc<AtomicUsize>);

impl MixedBendCreditReturn {
    /// Allocated off-thread at arm; both halves hold one clone.
    pub(super) fn new() -> Self {
        Self(Arc::new(AtomicUsize::new(0)))
    }

    /// Audio: return credits it no longer holds.
    pub(super) fn give_back(&self, credits: MixedIngressQueueCount) {
        if credits.as_usize() > 0 {
            self.0.fetch_add(credits.as_usize(), Ordering::Release);
        }
    }

    /// The merger: take every credit returned since the last take.
    pub(super) fn take(&self) -> MixedIngressQueueCount {
        MixedIngressQueueCount(self.0.swap(0, Ordering::Acquire))
    }

    /// Credits returned and not yet taken, for an invariant check.
    #[cfg(test)]
    pub(super) fn pending(&self) -> MixedIngressQueueCount {
        MixedIngressQueueCount(self.0.load(Ordering::Acquire))
    }
}

/// One bounded cell of the occurrence ledger and of the audio table.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[must_use]
pub(super) struct LiveOccurrenceCell(u32);

impl LiveOccurrenceCell {
    fn index(self) -> Option<usize> {
        usize::try_from(self.0).ok()
    }
}

/// How often a cell has been retired; a handle names exactly one occupancy of its cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[must_use]
pub(super) struct LiveOccurrenceGeneration(u32);

impl LiveOccurrenceGeneration {
    const FIRST: Self = Self(0);
}

/// One live input source as the merger orders it. Pedal state is kept per source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub(super) struct MixedLiveSource(u64);

impl MixedLiveSource {
    pub(super) const fn new(source: u64) -> Self {
        Self(source)
    }
}

/// What a sustain pedal or a bend reaches: one source's one channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub(super) struct MixedLiveScope {
    source: MixedLiveSource,
    channel: MidiChannel,
}

impl MixedLiveScope {
    pub(super) const fn new(source: MixedLiveSource, channel: MidiChannel) -> Self {
        Self { source, channel }
    }

    /// The channel this scope reaches on its source.
    #[cfg(feature = "mixed-transfer-rehearsal")]
    pub(super) const fn channel(self) -> MidiChannel {
        self.channel
    }
}

/// A merger-minted name for one live occurrence: a ledger cell and its generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub(super) struct LiveOccurrenceId {
    cell: LiveOccurrenceCell,
    generation: LiveOccurrenceGeneration,
}

/// What the audio half holds for one occupied cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedOccurrenceState {
    /// The onset was accepted; the release ends this identity.
    Sounding(NoteIdentity),
    /// The key is up but its scope's pedal holds the identity and its release hold.
    /// Only that scope's lift ends it.
    Sustained(NoteIdentity),
    /// A tombstone carrying the onset's first refusal; the release is consumed.
    Refused(IngressRefused),
    /// A tombstone for a key-down occurrence Panic ended, carrying the identity the
    /// Panic group released. The key-up is consumed and counted.
    Panicked(NoteIdentity),
    Stolen(NoteIdentity),
    /// A tombstone for a key-down occurrence a whole-owner reset ended, carrying the
    /// identity the reset group released. The fading owner serves no command after the
    /// reset boundary, so its key-up never reaches this table.
    #[cfg_attr(
        not(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        )),
        allow(dead_code, reason = "only the reset pair ends an owner")
    )]
    Reset(NoteIdentity),
}

/// How a release retired its cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedRetireCause {
    /// The release took the occurrence's reserved queue place and ends this identity.
    Released(NoteIdentity),
    Recalled {
        ended: NoteIdentity,
        key: LiveOccurrenceId,
    },
    /// The onset had been refused; the release was consumed and counted.
    AfterRefusal(IngressRefused),
    /// Panic had already ended this identity; the release was consumed and counted.
    AfterPanic(NoteIdentity),
    AfterSteal(NoteIdentity),
}

/// The audio half's acknowledgement that a cell is retired and may be reused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedRetired {
    pub(super) occurrence: LiveOccurrenceId,
    pub(super) cause: MixedRetireCause,
}

/// The sustained handles one lift retired, in cell order, which is also the order of
/// their identities in the lift's release group. A lift whose scope held no sustained
/// occurrence retires none.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedLifted {
    pub(super) recalled: Option<LiveOccurrenceId>,
    members: [Option<LiveOccurrenceId>; RELEASE_GROUP_CAPACITY],
}

impl MixedLifted {
    pub(super) const NONE: Self = Self {
        recalled: None,
        members: [None; RELEASE_GROUP_CAPACITY],
    };

    pub(super) fn retired(&self) -> impl Iterator<Item = LiveOccurrenceId> + '_ {
        self.members.iter().flatten().copied()
    }
}

/// A lift's retirements, or a refusal that leaves the pedal down and every member
/// sustained.
pub(super) type MixedLiftResult = Result<MixedLifted, MixedPedalRefused>;

/// How Panic ended one occurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedPanicEnd {
    /// The key was up under its pedal: the cell retired with the Panic.
    Retired(LiveOccurrenceId),
    /// The key was down: the cell is a tombstone until its key-up is consumed.
    Tombstoned(LiveOccurrenceId),
}

/// The occurrences one applied Panic ended, in cell order, which is also the order of
/// their identities in its release group, and the stamp the group was queued at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedPanicked {
    executed_at: SampleTime,
    ended: [Option<MixedPanicEnd>; RELEASE_GROUP_CAPACITY],
}

impl MixedPanicked {
    /// The execution stamp: the nominal stamp, or the ingress store's last accepted stamp
    /// when that is later, so a Panic is never refused for its order.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) const fn executed_at(&self) -> SampleTime {
        self.executed_at
    }

    pub(super) fn ended(&self) -> impl Iterator<Item = MixedPanicEnd> + '_ {
        self.ended.iter().flatten().copied()
    }
}

/// An applied Panic, or a refusal that changed no occurrence, hold or queue entry.
pub(super) type MixedPanicResult = Result<MixedPanicked, MixedPanicRefused>;

/// How a whole-owner reset ended one live occurrence of the fading owner.
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedResetEnd {
    /// The key was up under its pedal: the cell retired with the reset.
    Retired(LiveOccurrenceId),
    /// The key was down: the cell holds a `Reset` tombstone. Its key-up belongs to the
    /// successor owner's merger, which never sends it here.
    Tombstoned(LiveOccurrenceId),
}

/// The occurrences one whole-owner reset ended, in cell order, which is also the order
/// of their identities in its `Reset` release group.
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedResetEnded {
    ended: [Option<MixedResetEnd>; RELEASE_GROUP_CAPACITY],
}

#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
impl MixedResetEnded {
    pub(super) const NONE: Self = Self {
        ended: [None; RELEASE_GROUP_CAPACITY],
    };

    pub(super) fn ended(&self) -> impl Iterator<Item = MixedResetEnd> + '_ {
        self.ended.iter().flatten().copied()
    }
}

/// Why the fading owner refused to end its live occurrences for a reset. Every
/// occurrence, hold and queue entry is unchanged.
#[cfg(any(
    all(test, feature = "simulated-ingress"),
    feature = "mixed-transfer-rehearsal"
))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedResetLiveRefused {
    #[error("more live occurrences than one release group carries")]
    GroupCapacity,
    /// The table's sounding and sustained occurrences do not account for every hold the
    /// store has outstanding, so the group could not end every live obligation.
    #[error("{members} table occurrences do not account for {holds:?} outstanding holds")]
    Unaccounted { members: usize, holds: EventCount },
    #[error(transparent)]
    Ingress(IngressRefused),
}

/// Why the audio half refused a Panic. Every occurrence keeps its state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedPanicRefused {
    #[error("more live occurrences than one release group carries")]
    GroupCapacity,
    #[error(transparent)]
    Ingress(IngressRefused),
}

/// How the audio half applied a pedal-down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedPedalDown {
    /// The scope's pedal went down.
    Pressed,
    /// The pedal was already down because the scope's last lift was refused.
    AlreadyDown,
}

/// Why the audio half refused a pedal edge. The pedal and every member keep their state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedPedalRefused {
    #[error("no prepared pedal cell is free for another scope")]
    PedalTableFull,
    #[error("more sustained occurrences than one release group carries")]
    GroupCapacity,
    #[error(transparent)]
    Ingress(IngressRefused),
}

/// Why the audio half refused a command's handle. No cell changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedHandleRefused {
    #[error("live occurrence cell is outside the prepared table")]
    UnknownCell,
    #[error("live occurrence generation {offered:?} is older than the cell's {current:?}")]
    Stale {
        offered: LiveOccurrenceGeneration,
        current: LiveOccurrenceGeneration,
    },
    #[error("live occurrence generation {offered:?} was never issued; the cell is at {current:?}")]
    Unissued {
        offered: LiveOccurrenceGeneration,
        current: LiveOccurrenceGeneration,
    },
    #[error("live occurrence cell already holds an onset")]
    Occupied,
    #[error("live occurrence cell holds no onset to release")]
    NotOpen,
    #[error("live occurrence key is already up under the sustain pedal")]
    Sustained,
    #[error("live occurrence cell has spent its generations")]
    Exhausted,
    /// A whole-owner reset ended the occurrence; its owner takes no further input.
    #[error("live occurrence was ended by a whole-owner reset")]
    Reset,
}

/// The stamp a bend executed at and the members it wrote, in cell order. Each member
/// took one new entry at that stamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedBent {
    executed_at: SampleTime,
    members: [Option<LiveOccurrenceId>; RELEASE_GROUP_CAPACITY],
}

impl MixedBent {
    /// The bend command's nominal stamp, unchanged by the ingress order fence.
    #[cfg(test)]
    pub(super) const fn executed_at(&self) -> SampleTime {
        self.executed_at
    }

    pub(super) fn written(&self) -> impl Iterator<Item = LiveOccurrenceId> + '_ {
        self.members.iter().flatten().copied()
    }
}

/// A bend's members, or a refusal that changed no value and no entry.
pub(super) type MixedBendResult = Result<MixedBent, MixedBendRefused>;

/// Why the audio half refused a bend. The scope keeps its value and every entry stays.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedBendRefused {
    #[error("no prepared bend cell is free for another scope")]
    BendTableFull,
    #[error("more live occurrences in the scope than one bend fanout carries")]
    GroupCapacity,
    /// The command carried fewer credits than the scope has members. A typed bend
    /// carries the live hold entitlement, which bounds the members, so only a forged
    /// command reaches this.
    #[error("{members} bend members exceed the command's {granted:?} credits")]
    Credits {
        granted: MixedIngressQueueCount,
        members: usize,
    },
    #[error(transparent)]
    Ingress(IngressRefused),
}

/// Why the merger could not submit a bend. A physical push fault retains the
/// minted command; other refusals mint nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedBendSubmitError {
    #[error("mixed ingress transfer is halted")]
    Halted,
    #[error("mixed ingress bend command queue refused a minted packet")]
    PhysicalPush,
    #[error("no command-ring place for a bend")]
    Full,
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    #[error("bend precedes a queued Panic at {0:?}")]
    BehindPanic(SampleTime),
    #[error("no prepared bend scope cell is free")]
    ScopeCapacity,
    /// Too few bend credits are free; they return as audio serves earlier commands and
    /// drains earlier bend entries.
    #[error("a bend needs {needed:?} bend credits, {available:?} are free")]
    Credits {
        needed: MixedIngressQueueCount,
        available: MixedIngressQueueCount,
    },
    #[error("mixed ingress command identity is exhausted")]
    IdentityExhausted,
}

/// Why the merger could not stage an onset. A physical push fault retains the
/// minted command; other refusals mint nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedOnsetSubmitError {
    #[error("mixed ingress transfer is halted")]
    Halted,
    #[error("mixed ingress onset command queue refused a minted packet")]
    PhysicalPush,
    #[error("no command-ring place for an onset and its reserved release")]
    Full,
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    #[error("onset precedes a queued Panic at {0:?}")]
    BehindPanic(SampleTime),
    /// The onset's scope may carry a non-zero bend, and no credit is free for the
    /// inherited bend entry. An onset on an unbent scope needs none.
    #[error("no bend credit is free for the onset's inherited bend")]
    BendCredit,
    #[error("mixed ingress command or live occurrence identity is exhausted")]
    IdentityExhausted,
    /// Defensive: the vacant handle refused to open after its onset was minted as this
    /// command. The merger halted; the command keeps its journal entry, its queue place
    /// or pending slot and its bend credit, and no handle holds a release place.
    #[error("the merger ledger refused the handle of minted onset {0:?}")]
    LedgerDefect(MixedIngressCommandId),
}

/// Why the merger could not submit a pedal edge. A physical push fault retains
/// the minted command and its ledger charge; other refusals change no state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
#[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
pub(super) enum MixedPedalSubmitError {
    #[error("mixed ingress transfer is halted")]
    Halted,
    #[error("mixed ingress pedal command queue refused a minted packet")]
    PhysicalPush,
    #[error("no command-ring place for a pedal-down and its reserved lift")]
    Full,
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    #[error("pedal edge precedes a queued Panic at {0:?}")]
    BehindPanic(SampleTime),
    #[error("the reserved pedal-lift place is unavailable")]
    ReservedPlaceUnavailable,
    #[error("mixed ingress command identity is exhausted")]
    IdentityExhausted,
}

/// Why the merger refused a Panic. A physical push fault retains the minted
/// command and its protected place; other refusals mint nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
#[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
pub(super) enum MixedPanicSubmitError {
    #[error("mixed ingress transfer is halted")]
    Halted,
    #[error("mixed ingress Panic command queue refused a minted packet")]
    PhysicalPush,
    #[error("an earlier Panic {0:?} still holds the protected place")]
    Pending(MixedIngressCommandId),
    #[error("Panic precedes an already submitted Panic at {0:?}")]
    BehindPanic(SampleTime),
    #[error("Panic at {at:?} is refused until audio opens the quantum after Panic at {previous:?}")]
    SameServiceQuantum {
        previous: SampleTime,
        at: SampleTime,
    },
    #[error("mixed ingress command identity is exhausted")]
    IdentityExhausted,
}

/// Why the merger could not submit a release. A physical push fault retains the
/// minted command and moves the handle into releasing state; other refusals
/// keep the handle open with its reserved place.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(super) enum MixedReleaseSubmitError {
    #[error("mixed ingress transfer is halted")]
    Halted,
    #[error("mixed ingress release command queue refused a minted packet")]
    PhysicalPush,
    #[error("the live occurrence is not open at the merger")]
    NotOpen(LiveOccurrenceId),
    #[error("the live occurrence's reserved release place is unavailable")]
    ReservedPlaceUnavailable(LiveOccurrenceId),
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    #[error("release precedes a queued Panic at {0:?}")]
    BehindPanic(SampleTime),
    #[error("mixed ingress command identity is exhausted")]
    IdentityExhausted(LiveOccurrenceId),
    /// Defensive: an open handle found no reserved release place to spend. The merger
    /// halted before minting; the handle stays open.
    #[error("the open live occurrence holds no reserved release place")]
    ReservationDefect(LiveOccurrenceId),
    /// Defensive: the open handle refused to begin releasing after its release was
    /// minted as this command. The merger halted; the command keeps its journal entry
    /// and its queue place or pending slot.
    #[error("the merger ledger refused to release under minted command {0:?}")]
    LedgerDefect(MixedIngressCommandId),
}

/// One cell's use, shared by the merger ledger and the audio table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CellUse<S> {
    Free(LiveOccurrenceGeneration),
    Held(LiveOccurrenceGeneration, S),
    Exhausted,
}

/// The merger's side of one cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LedgerHold {
    /// Onset staged; one ring place stays reserved for the release.
    Open,
    /// The release was submitted as this command; the cell waits for `Retired`.
    Releasing(MixedIngressCommandId),
    /// Audio served the release under the pedal; the cell waits for a lift's `Retired`
    /// and owns no ring place.
    Sustained,
}

/// Audio membership as established by collected results, independent of a
/// release command that may already have been submitted behind this result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LedgerSound {
    Pending,
    Sounding,
    Refused,
    Panicked,
    Stolen,
    Recallable,
}

/// One handle's reservation state and its independently collected audio state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LedgerOccupant {
    hold: LedgerHold,
    sound: LedgerSound,
    opened_by: MixedIngressCommandId,
}

/// The off-thread merger's fixed occurrence ledger. It mints handles and frees a cell
/// only when it collects the audio half's retirement of that exact handle.
#[derive(Debug)]
pub(super) struct MixedOccurrenceLedger {
    cells: Vec<CellUse<LedgerOccupant>>,
    scopes: Vec<Option<MixedLiveScope>>,
}

impl MixedOccurrenceLedger {
    #[cfg(test)]
    pub(super) fn prepare_original(width: MixedIngressQueueCount) -> Self {
        Self {
            cells: vec![CellUse::Free(LiveOccurrenceGeneration::FIRST); width.as_usize()],
            scopes: vec![None; width.as_usize()],
        }
    }

    /// The lowest free cell's next handle, without taking it.
    pub(super) fn vacant(&self) -> Option<LiveOccurrenceId> {
        self.cells
            .iter()
            .enumerate()
            .find_map(|(index, cell)| match cell {
                CellUse::Free(generation) => Some(LiveOccurrenceId {
                    cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                    generation: *generation,
                }),
                CellUse::Held(..) | CellUse::Exhausted => None,
            })
    }

    fn cell_mut(&mut self, occurrence: LiveOccurrenceId) -> Option<&mut CellUse<LedgerOccupant>> {
        self.cells.get_mut(occurrence.cell.index()?)
    }

    fn cell(&self, occurrence: LiveOccurrenceId) -> Option<CellUse<LedgerOccupant>> {
        self.cells.get(occurrence.cell.index()?).copied()
    }

    /// Take a handle `vacant` returned once its onset holds command custody.
    pub(super) fn open(
        &mut self,
        occurrence: LiveOccurrenceId,
        scope: MixedLiveScope,
        command: MixedIngressCommandId,
    ) -> bool {
        let Some(index) = occurrence.cell.index() else {
            return false;
        };
        match (self.cells.get_mut(index), self.scopes.get_mut(index)) {
            (Some(cell), Some(held_scope)) if *cell == CellUse::Free(occurrence.generation) => {
                *cell = CellUse::Held(
                    occurrence.generation,
                    LedgerOccupant {
                        hold: LedgerHold::Open,
                        sound: LedgerSound::Pending,
                        opened_by: command,
                    },
                );
                *held_scope = Some(scope);
                true
            }
            (Some(_), Some(_)) | (Some(_), None) | (None, Some(_)) | (None, None) => false,
        }
    }

    pub(super) fn is_open(&self, occurrence: LiveOccurrenceId) -> bool {
        matches!(
            self.cell(occurrence),
            Some(CellUse::Held(generation, LedgerOccupant { hold: LedgerHold::Open, .. }))
                if generation == occurrence.generation
        )
    }

    fn sound_of(&self, occurrence: LiveOccurrenceId) -> Option<LedgerSound> {
        match self.cell(occurrence) {
            Some(CellUse::Held(generation, held)) if generation == occurrence.generation => {
                Some(held.sound)
            }
            Some(_) | None => None,
        }
    }

    #[cfg(test)]
    pub(super) fn is_pending(&self, occurrence: LiveOccurrenceId) -> bool {
        self.sound_of(occurrence) == Some(LedgerSound::Pending)
    }

    pub(super) fn is_pending_from(
        &self,
        occurrence: LiveOccurrenceId,
        command: MixedIngressCommandId,
    ) -> bool {
        matches!(
            self.cell(occurrence),
            Some(CellUse::Held(generation, LedgerOccupant {
                sound: LedgerSound::Pending,
                opened_by,
                ..
            })) if generation == occurrence.generation && opened_by == command
        )
    }

    /// Apply the onset's ordered result without changing a later submitted
    /// release's reservation state.
    pub(super) fn settle_onset(
        &mut self,
        occurrence: LiveOccurrenceId,
        command: MixedIngressCommandId,
        accepted: bool,
    ) -> bool {
        match self.cell_mut(occurrence) {
            Some(CellUse::Held(generation, held))
                if *generation == occurrence.generation
                    && held.sound == LedgerSound::Pending
                    && held.opened_by == command =>
            {
                held.sound = if accepted {
                    LedgerSound::Sounding
                } else {
                    LedgerSound::Refused
                };
                true
            }
            Some(_) | None => false,
        }
    }

    pub(super) fn is_releasing(
        &self,
        occurrence: LiveOccurrenceId,
        command: MixedIngressCommandId,
    ) -> bool {
        matches!(
            self.cell(occurrence),
            Some(CellUse::Held(generation, LedgerOccupant { hold: LedgerHold::Releasing(id), .. }))
                if generation == occurrence.generation && id == command
        )
    }

    pub(super) fn release_result_matches_sound(
        &self,
        occurrence: LiveOccurrenceId,
        cause: MixedRetireCause,
    ) -> bool {
        if let MixedRetireCause::Recalled { key, .. } = cause {
            return self.is_sounding(occurrence) && self.latest_recallable() == Some(key);
        }
        if matches!(cause, MixedRetireCause::Released(_)) && self.latest_recallable().is_some() {
            return false;
        }
        matches!(
            (self.sound_of(occurrence), cause),
            (Some(LedgerSound::Sounding), MixedRetireCause::Released(_))
                | (
                    Some(LedgerSound::Refused),
                    MixedRetireCause::AfterRefusal(_)
                )
                | (Some(LedgerSound::Panicked), MixedRetireCause::AfterPanic(_))
                | (
                    Some(LedgerSound::Stolen | LedgerSound::Recallable),
                    MixedRetireCause::AfterSteal(_)
                )
        )
    }

    pub(super) fn is_sounding(&self, occurrence: LiveOccurrenceId) -> bool {
        self.sound_of(occurrence) == Some(LedgerSound::Sounding)
    }

    /// A lift retires exactly the collected sounding cells whose keys are up
    /// under this scope's pedal, in cell order.
    pub(super) fn can_retire_lift(&self, scope: MixedLiveScope, lifted: &MixedLifted) -> bool {
        lifted.recalled
            == lifted
                .retired()
                .next()
                .and_then(|_| self.latest_recallable())
            && Self::dense(&lifted.members)
            && lifted
                .retired()
                .eq(self.cells.iter().enumerate().filter_map(|(index, cell)| {
                    let CellUse::Held(generation, held) = cell else {
                        return None;
                    };
                    if held.hold != LedgerHold::Sustained
                        || held.sound != LedgerSound::Sounding
                        || self.scopes.get(index).copied().flatten() != Some(scope)
                    {
                        return None;
                    }
                    Some(LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    })
                }))
    }

    fn dense<T>(members: &[Option<T>; RELEASE_GROUP_CAPACITY]) -> bool {
        let mut ended = false;
        for member in members {
            if member.is_none() {
                ended = true;
            } else if ended {
                return false;
            }
        }
        true
    }

    /// Panic ends exactly the collected sounding cells, retiring sustained
    /// keys and tombstoning keys still down, in cell order.
    pub(super) fn can_settle_panic(&self, panicked: &MixedPanicked) -> bool {
        Self::dense(&panicked.ended)
            && panicked
                .ended()
                .eq(self.cells.iter().enumerate().filter_map(|(index, cell)| {
                    let CellUse::Held(generation, held) = cell else {
                        return None;
                    };
                    if held.sound != LedgerSound::Sounding {
                        return None;
                    }
                    let occurrence = LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    };
                    Some(match held.hold {
                        LedgerHold::Sustained => MixedPanicEnd::Retired(occurrence),
                        LedgerHold::Open | LedgerHold::Releasing(_) => {
                            MixedPanicEnd::Tombstoned(occurrence)
                        }
                    })
                }))
    }

    /// Check a bend's entire member list against the audio membership established
    /// by earlier collected results, independent of later submitted releases.
    pub(super) fn can_report_bend(
        &self,
        scope: MixedLiveScope,
        at: SampleTime,
        credits: MixedIngressQueueCount,
        bent: &MixedBent,
    ) -> bool {
        if bent.executed_at != at {
            return false;
        }
        Self::dense(&bent.members)
            && bent.written().count() <= credits.as_usize()
            && bent
                .written()
                .eq(self.cells.iter().enumerate().filter_map(|(index, cell)| {
                    let CellUse::Held(generation, held) = cell else {
                        return None;
                    };
                    if held.sound != LedgerSound::Sounding
                        || self.scopes.get(index).copied().flatten() != Some(scope)
                    {
                        return None;
                    }
                    Some(LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    })
                }))
    }

    /// Mark a key-down occurrence ended by a collected Panic. Its exact
    /// key-up must still retire the held cell later.
    pub(super) fn tombstone(&mut self, occurrence: LiveOccurrenceId) -> bool {
        self.end_key_down(occurrence, LedgerSound::Panicked)
    }
    pub(super) fn recall(&mut self, occurrence: LiveOccurrenceId) -> bool {
        if let Some(CellUse::Held(generation, held)) = self.cell_mut(occurrence)
            && *generation == occurrence.generation
            && held.sound == LedgerSound::Recallable
        {
            held.sound = LedgerSound::Sounding;
            true
        } else {
            false
        }
    }
    fn latest_recallable(&self) -> Option<LiveOccurrenceId> {
        self.cells
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| {
                let CellUse::Held(generation, held) = cell else {
                    return None;
                };
                if held.sound != LedgerSound::Recallable {
                    return None;
                }
                Some((
                    held.opened_by.0,
                    LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    },
                ))
            })
            .max_by_key(|(order, _)| *order)
            .map(|(_, key)| key)
    }

    pub(super) fn forget_recallable_keys(&mut self) {
        for cell in &mut self.cells {
            if let CellUse::Held(_, held) = cell
                && held.sound == LedgerSound::Recallable
            {
                held.sound = LedgerSound::Stolen;
            }
        }
    }

    pub(super) fn stolen(&mut self, occurrence: LiveOccurrenceId, recallable: bool) -> bool {
        self.end_key_down(
            occurrence,
            if recallable {
                LedgerSound::Recallable
            } else {
                LedgerSound::Stolen
            },
        )
    }
    fn end_key_down(&mut self, occurrence: LiveOccurrenceId, cause: LedgerSound) -> bool {
        match self.cell_mut(occurrence) {
            Some(CellUse::Held(generation, held))
                if *generation == occurrence.generation
                    && held.sound == LedgerSound::Sounding
                    && held.hold != LedgerHold::Sustained =>
            {
                held.sound = cause;
                true
            }
            Some(_) | None => false,
        }
    }

    /// Mark an open handle's release as submitted under `command`.
    pub(super) fn begin_release(
        &mut self,
        occurrence: LiveOccurrenceId,
        command: MixedIngressCommandId,
    ) -> bool {
        match self.cell_mut(occurrence) {
            Some(CellUse::Held(generation, held))
                if *generation == occurrence.generation && held.hold == LedgerHold::Open =>
            {
                held.hold = LedgerHold::Releasing(command);
                true
            }
            Some(_) | None => false,
        }
    }

    /// Settle the release command `command` for `occurrence` against the collected
    /// outcome. Returns `true` when the release's reserved place returns to the handle.
    /// A result that names no releasing command of this ledger changes nothing.
    pub(super) fn settle_release(
        &mut self,
        command: MixedIngressCommandId,
        occurrence: LiveOccurrenceId,
        retired: Option<MixedRetired>,
    ) -> bool {
        let Some(cell) = self.cell_mut(occurrence) else {
            return false;
        };
        let CellUse::Held(generation, held) = cell else {
            return false;
        };
        if *generation != occurrence.generation || held.hold != LedgerHold::Releasing(command) {
            return false;
        }
        match retired {
            Some(retired) if retired.occurrence == occurrence => {
                *cell = CellUse::retired(occurrence.generation);
                false
            }
            // A refused release returns custody, with its reserved place, to the merger.
            Some(_) | None => {
                held.hold = LedgerHold::Open;
                true
            }
        }
    }

    /// Settle the release command `command` that audio served under the pedal.
    pub(super) fn sustain(
        &mut self,
        command: MixedIngressCommandId,
        occurrence: LiveOccurrenceId,
    ) -> bool {
        match self.cell_mut(occurrence) {
            Some(CellUse::Held(generation, held))
                if *generation == occurrence.generation
                    && held.hold == LedgerHold::Releasing(command)
                    && held.sound == LedgerSound::Sounding =>
            {
                held.hold = LedgerHold::Sustained;
                true
            }
            Some(_) | None => false,
        }
    }

    /// Free a sustained cell a collected lift or Panic retired.
    pub(super) fn retire_sustained(&mut self, occurrence: LiveOccurrenceId) -> bool {
        let Some(cell) = self.cell_mut(occurrence) else {
            return false;
        };
        if !matches!(
            *cell,
            CellUse::Held(
                generation,
                LedgerOccupant {
                    hold: LedgerHold::Sustained,
                    sound: LedgerSound::Sounding,
                    ..
                },
            ) if generation == occurrence.generation
        ) {
            return false;
        }
        *cell = CellUse::retired(occurrence.generation);
        true
    }

    pub(super) fn is_sustained(&self, occurrence: LiveOccurrenceId) -> bool {
        matches!(
            self.cell(occurrence),
            Some(CellUse::Held(generation, LedgerOccupant { hold: LedgerHold::Sustained, .. }))
                if generation == occurrence.generation
        )
    }

    /// Drop every cell's scope slot, so `vacant` still names a cell that `open` refuses.
    #[cfg(all(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn forget_scopes(&mut self) {
        self.scopes.clear();
    }

    /// Retire every cell's generations except the first `free` cells, which stay vacant.
    #[cfg(all(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn exhaust_cells_after(&mut self, free: usize) {
        for cell in self.cells.iter_mut().skip(free) {
            *cell = CellUse::Exhausted;
        }
    }

    /// Cells the ledger was prepared with.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn width(&self) -> usize {
        self.cells.len()
    }

    /// Handles the merger has opened and not yet seen retired.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.cells
            .iter()
            .filter(|cell| matches!(cell, CellUse::Held(..)))
            .count()
    }

    /// Every handle the merger still holds, in cell order, with its reservation state,
    /// for an off-thread teardown.
    #[cfg(feature = "mixed-transfer-rehearsal")]
    pub(super) fn held_handles(&self) -> Vec<(LiveOccurrenceId, LedgerHold)> {
        self.cells
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| match cell {
                CellUse::Held(generation, held) => Some((
                    LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    },
                    held.hold,
                )),
                CellUse::Free(_) | CellUse::Exhausted => None,
            })
            .collect()
    }
}

/// The merger's view of one scope's pedal. A scope with neither latch is up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PedalLatch {
    /// The effective pedal-down `pressed_by`, or a refused lift that returned the
    /// reservation, holds one ring place for the scope's lift.
    Down { pressed_by: MixedIngressCommandId },
    /// The lift was submitted as this command in the reserved place.
    Lifting(MixedIngressCommandId),
}

/// What the merger does with one pedal edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
pub(super) enum MixedPedalEdge {
    /// The edge changes the merger's pedal state and must be submitted.
    Effective,
    /// A down while down or an up while up: consumed and counted, no place spent.
    Redundant,
}

/// The off-thread merger's pedal state per scope. It decides which edges are effective
/// and accounts the ring place each effective pedal-down reserves for its lift. Audio
/// keeps its own pedal state; this one only orders and reserves.
#[derive(Debug)]
pub(super) struct MixedPedalLedger {
    cells: Vec<Option<(MixedLiveScope, PedalLatch)>>,
    reserved: usize,
    #[cfg(test)]
    redundant: EventCount,
}

impl MixedPedalLedger {
    /// One cell per ring place: every latched scope owns a reserved place or an
    /// in-flight lift command.
    #[cfg(test)]
    pub(super) fn prepare_original(width: MixedIngressQueueCount) -> Self {
        Self {
            cells: vec![None; width.as_usize()],
            reserved: 0,
            #[cfg(test)]
            redundant: EventCount::NONE,
        }
    }

    fn latch(&self, scope: MixedLiveScope) -> Option<PedalLatch> {
        self.cells
            .iter()
            .flatten()
            .find_map(|(held, latch)| (*held == scope).then_some(*latch))
    }

    fn latch_mut(&mut self, scope: MixedLiveScope) -> Option<&mut PedalLatch> {
        self.cells
            .iter_mut()
            .flatten()
            .find_map(|(held, latch)| (*held == scope).then_some(latch))
    }

    /// Classify an edge against the merger's pedal state, counting a redundant one.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn classify(&mut self, scope: MixedLiveScope, down: bool) -> MixedPedalEdge {
        let effective = match self.latch(scope) {
            Some(PedalLatch::Down { .. }) => !down,
            Some(PedalLatch::Lifting(_)) | None => down,
        };
        if effective {
            MixedPedalEdge::Effective
        } else {
            #[cfg(test)]
            {
                self.redundant = self
                    .redundant
                    .checked_add(EventCount::measured(1))
                    .unwrap_or(self.redundant);
            }
            MixedPedalEdge::Redundant
        }
    }

    /// Whether an effective down can latch: its scope already has a cell, or one is free.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn can_press(&self, scope: MixedLiveScope) -> bool {
        self.latch(scope).is_some() || self.cells.iter().any(Option::is_none)
    }

    /// Latch an effective pedal-down submitted as `command` and reserve its lift's place.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn press(&mut self, scope: MixedLiveScope, command: MixedIngressCommandId) {
        let latch = PedalLatch::Down {
            pressed_by: command,
        };
        if let Some(held) = self.latch_mut(scope) {
            *held = latch;
        } else if let Some(cell) = self.cells.iter_mut().find(|cell| cell.is_none()) {
            *cell = Some((scope, latch));
        } else {
            debug_assert!(false, "can_press admitted the pedal-down");
            return;
        }
        self.reserved += 1;
    }

    /// Release one lift reservation so the lift itself can take the place.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn take_reservation(&mut self) {
        self.reserved -= 1;
    }

    /// Undo [`Self::take_reservation`] when the lift could not be pushed.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn return_reservation(&mut self) {
        self.reserved += 1;
    }

    /// Record the lift pushed as `command` into the scope's former reservation.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn lift(&mut self, scope: MixedLiveScope, command: MixedIngressCommandId) {
        if let Some(latch) = self.latch_mut(scope) {
            *latch = PedalLatch::Lifting(command);
        }
    }

    /// The pedal-down command that latched the scope's current reservation.
    fn pressed_by(&self, scope: MixedLiveScope) -> Option<MixedIngressCommandId> {
        match self.latch(scope)? {
            PedalLatch::Down { pressed_by } => Some(pressed_by),
            PedalLatch::Lifting(_) => None,
        }
    }

    /// Settle a collected pedal-down. Audio refuses a merger's down only when its pedal
    /// table is full, which the one-cell-per-place width excludes; if it happens while
    /// this down is still the scope's latch, the reservation is returned and the scope
    /// is up again, as it is on audio.
    pub(super) fn settle_down(
        &mut self,
        command: MixedIngressCommandId,
        scope: MixedLiveScope,
        refused: bool,
    ) {
        if refused && self.pressed_by(scope) == Some(command) {
            self.clear(scope);
            self.reserved -= 1;
        }
    }

    /// Settle a collected lift. An applied lift unlatches its scope. A refused lift
    /// leaves the pedal down on audio: if it is still the scope's latest edge, its place
    /// becomes the scope's lift reservation again; otherwise a newer pedal-down already
    /// reserves for the scope and the place returns to the ring.
    pub(super) fn settle_lift(
        &mut self,
        command: MixedIngressCommandId,
        scope: MixedLiveScope,
        refused: bool,
    ) {
        if self.latch(scope) != Some(PedalLatch::Lifting(command)) {
            return;
        }
        if refused {
            if let Some(latch) = self.latch_mut(scope) {
                *latch = PedalLatch::Down {
                    pressed_by: command,
                };
            }
            self.reserved += 1;
        } else {
            self.clear(scope);
        }
    }

    fn clear(&mut self, scope: MixedLiveScope) {
        if let Some(cell) = self
            .cells
            .iter_mut()
            .find(|cell| cell.is_some_and(|(held, _)| held == scope))
        {
            *cell = None;
        }
    }

    /// Ring places reserved for lifts.
    pub(super) const fn reserved(&self) -> usize {
        self.reserved
    }

    /// Redundant pedal edges consumed at the merger.
    #[cfg(test)]
    pub(super) const fn redundant(&self) -> EventCount {
        self.redundant
    }

    /// Whether the merger considers the scope's pedal down.
    #[cfg(test)]
    pub(super) fn is_down(&self, scope: MixedLiveScope) -> bool {
        matches!(self.latch(scope), Some(PedalLatch::Down { .. }))
    }
}

/// One occupied audio cell: the occurrence's scope and what it names.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldKey {
    order: MixedIngressCommandId,
    key: crate::quantities::MidiNote,
    velocity: crate::quantities::Velocity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Occupant {
    held_key: Option<HeldKey>,
    scope: MixedLiveScope,
    state: MixedOccurrenceState,
}

/// The audio half's fixed occurrence table: the authority on what each handle names,
/// on which scopes' pedals are down, and on each scope's bend.
#[derive(Debug)]
pub(super) struct MixedOccurrenceTable {
    cells: Vec<CellUse<Occupant>>,
    pedals: Vec<Option<MixedLiveScope>>,
    /// Scopes whose bend is not zero; a zero bend frees its cell.
    bends: Vec<Option<(MixedLiveScope, Cents)>>,
    released_after_refusal: EventCount,
    released_after_panic: EventCount,
}

impl MixedOccurrenceTable {
    /// Allocated off-thread at arm, with distinct pedal and bend scope bounds.
    #[cfg(test)]
    pub(super) fn prepare_original(
        width: MixedIngressQueueCount,
        pedal_scopes: MixedIngressQueueCount,
        bend_scopes: MixedBendScopeCapacity,
    ) -> Self {
        Self {
            cells: vec![CellUse::Free(LiveOccurrenceGeneration::FIRST); width.as_usize()],
            pedals: vec![None; pedal_scopes.as_usize()],
            bends: vec![None; bend_scopes.as_usize()],
            released_after_refusal: EventCount::NONE,
            released_after_panic: EventCount::NONE,
        }
    }

    /// Scopes whose pedal is down, in cell order, for an off-thread teardown.
    #[cfg(test)]
    pub(super) fn pedals_down(&self) -> Vec<MixedLiveScope> {
        self.pedals.iter().flatten().copied().collect()
    }

    /// Every occupied cell, in cell order, for an off-thread teardown.
    pub(super) fn occupied(&self) -> Vec<(LiveOccurrenceId, MixedOccurrenceState)> {
        self.cells
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| match cell {
                CellUse::Held(generation, occupant) => Some((
                    LiveOccurrenceId {
                        cell: LiveOccurrenceCell(u32::try_from(index).ok()?),
                        generation: *generation,
                    },
                    occupant.state,
                )),
                CellUse::Free(_) | CellUse::Exhausted => None,
            })
            .collect()
    }

    /// Scopes whose non-zero bend audio holds a cell for.
    #[cfg(all(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) fn bend_cells_held(&self) -> usize {
        self.bends.iter().flatten().count()
    }

    /// Releases consumed by a refused onset's tombstone.
    #[cfg(test)]
    pub(super) const fn released_after_refusal(&self) -> EventCount {
        self.released_after_refusal
    }

    /// Key-ups consumed by a tombstone Panic left.
    #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
    pub(super) const fn released_after_panic(&self) -> EventCount {
        self.released_after_panic
    }
}

#[cfg(test)]
mod tests;
