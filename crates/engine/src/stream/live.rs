//! Live offers under the exclusive stream minter; no preparation or retirement.
use super::StreamControl;
use crate::{identity::NoteIdentity, quantities::HeldNoteCount, time::SampleTime};
impl StreamControl {
    /// The new stopped pair has already installed this anchor on audio.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn synchronize_replacement_anchor(&mut self, anchor: crate::time::StreamAnchor) {
        self.anchor = anchor;
    }

    /// Offer a live note-on into a producer's ingress store.
    ///
    /// Articulated targets require physical key occurrences, channel ownership and
    /// recall. The mixed live owner under `mixed-transfer-rehearsal` tracks these.
    ///
    /// The off-thread half owns the minter, so the offer is made here rather than on the
    /// store: an identity minted from any other table is one the renderer refuses as
    /// foreign, and this is what makes that unrepresentable.
    ///
    /// `HOST-INV-009`'s three resources are acquired together or not at all, and the store
    /// names which one was exhausted.
    #[cfg(feature = "simulated-ingress")]
    pub fn offer_note_on(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
        velocity: crate::quantities::Velocity,
    ) -> Result<NoteIdentity, crate::ingress::IngressRefused> {
        // **Before the mint and before the hold**, because a slot that names another plan is
        // not a shortage to recover from — it is an offer that would play the wrong note.
        // The renderer does not re-check this: `note_target` applies the slot's index to
        // whichever plan is rendering, so nothing downstream can catch it.
        if note.plan() != self.plan.id() {
            return Err(crate::ingress::IngressRefused::ForeignSlot {
                slot: note.plan(),
                stream: self.plan.id(),
            });
        }
        if self
            .plan
            .note_targets()
            .get(note.index())
            .is_none_or(|target| {
                target.articulation != crate::schedule::exact::notes::Articulation::Polyphonic
            })
        {
            return Err(crate::ingress::IngressRefused::OccurrenceOwnerRequired { slot: note });
        }
        self.offer_articulated_note_on(
            store,
            time,
            note,
            key,
            velocity,
            crate::articulation::PreparedVoiceArticulation::NONE,
        )
    }

    /// Internal offer path for callers that own physical key-occurrence tracking and recall
    /// (such as [`crate::host::live::LiveInputStream`]).
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn offer_articulated_note_on(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        note: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
        velocity: crate::quantities::Velocity,
        articulation: crate::articulation::PreparedVoiceArticulation,
    ) -> Result<NoteIdentity, crate::ingress::IngressRefused> {
        if note.plan() != self.plan.id() {
            return Err(crate::ingress::IngressRefused::ForeignSlot {
                slot: note.plan(),
                stream: self.plan.id(),
            });
        }
        // The authoritative minter may not move while a candidate holds a snapshot of it,
        // and a mint is exactly a move. Refused rather than allowed to rewind: ADR-0050
        // clause 8 scopes activation to a stream whose note producers are compiled, so a
        // live producer beside a pending activation is out of scope, not supported.
        self.latch_store(store)?;
        let policy = self
            .plan
            .stealing_for_producer(note, Some(store.producer()));
        let identity = store.offer_note_on(
            &mut self.minter,
            policy,
            crate::ingress::LiveOnset {
                time,
                note,
                key,
                velocity,
                articulation,
            },
        )?;
        self.live_notes_open =
            HeldNoteCount::measured(self.live_notes_open.get().saturating_add(1));
        Ok(identity)
    }

    /// Offer a live parameter write into this stream's ingress store.
    ///
    /// It needs no minter, and it is here anyway: the stream latches one store, and an
    /// offer that bypassed that latch would let a second store fill a queue the stream never
    /// adopted — and overwrite the first store's cumulative counters in the report, because
    /// the drain mirrors those totals rather than accumulating them.
    #[cfg(feature = "simulated-ingress")]
    pub fn offer_parameter(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        slot: crate::plan::ParameterSlot,
        value: crate::quantities::ParameterValue,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_parameter(time, slot, value)
    }

    /// Offer a validated controller write through this stream's one ingress store.
    pub fn offer_controller(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: SampleTime,
        change: crate::controller::ControllerChange,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_controller(time, change)
    }

    /// Offer per-note pressure or release velocity through this stream's identity owner.
    pub fn offer_expression(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: SampleTime,
        identity: NoteIdentity,
        expression: crate::controller::NoteExpression,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_expression(&mut self.minter, time, identity, expression)
    }

    /// Whether `identity` is still live (not released, stolen, or pending end) in `store`.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn is_note_live(
        &self,
        store: &crate::ingress::PerformanceIngress,
        identity: NoteIdentity,
    ) -> bool {
        identity.table() == self.minter.id()
            && store.owns(identity)
            && self.minter.resolve(identity) == crate::identity::Resolution::Live
            && !store.is_pending_ended(identity)
    }

    /// Offer a per-note bend through this stream's minter (`SOUND-INV-021`).
    pub fn offer_bend(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        identity: NoteIdentity,
        cents: crate::quantities::Cents,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_bend(&mut self.minter, time, identity, cents)
    }

    /// Adopt this stream's one ingress store, or refuse a second.
    ///
    /// **Two checks, and they answer different questions.** This stream may serve one store,
    /// because two would each hold the producer's whole entitlement; and this store may be
    /// served by one stream, because its entitlement and its identity range would otherwise
    /// come from different plans. The mark the second check sets lives on the **store**, so
    /// the audio-thread half verifies the same adoption instead of keeping a latch of its
    /// own that could disagree with this one.
    pub(crate) fn latch_store(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
    ) -> Result<(), crate::ingress::IngressRefused> {
        // **A candidate outstanding refuses every offer, and for two reasons that would
        // otherwise be checked in two places.** The authoritative minter may not move while a
        // candidate holds a snapshot of it, so a mint would have its generation rewound by
        // that candidate's promotion. And `plan_activation` refuses once a store is adopted,
        // which is what keeps a live producer out of ADR-0050 clause 8's scope — but that
        // check runs when the candidate is *built*, so adopting a store afterwards walks
        // straight past it. An independent review found that ordering: a parameter offer,
        // which mints nothing and so had no reason of its own to refuse, adopted a store
        // between a candidate's build and its offer.
        if self.live_candidates > 0 {
            return Err(crate::ingress::IngressRefused::CandidateOutstanding);
        }
        if let Some(latched) = self.ingress_store
            && latched != store.id()
        {
            return Err(crate::ingress::IngressRefused::ForeignStore {
                latched,
                offered: store.id(),
            });
        }
        // **Adopt first, record second.** Recording the id before the fallible adoption
        // poisoned the control: a refused foreign store left its id latched here, and the
        // control's own store was then rejected as foreign for the rest of the stream. A
        // refusal must leave the stream exactly as it found it, which is the same rule every
        // activation refusal follows. An independent review found the ordering.
        store.adopt(self.epoch)?;
        self.ingress_store = Some(store.id());
        Ok(())
    }

    /// Offer the release of a live note this stream's minter opened.
    ///
    /// Freeing the index is a move of the authoritative minter too, so it takes the same
    /// refusal while a candidate is outstanding.
    #[cfg(feature = "simulated-ingress")]
    pub fn offer_note_off(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        identity: NoteIdentity,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_note_off(&mut self.minter, time, identity)?;
        self.live_notes_open =
            HeldNoteCount::measured(self.live_notes_open.get().saturating_sub(1));
        Ok(())
    }

    /// Release a note occurrence tracked by a live physical-key host, gracefully handling
    /// transferred steal records evicted after repeated steals on the same voice.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn offer_held_note_off(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        time: crate::time::SampleTime,
        identity: NoteIdentity,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_held_note_off(&mut self.minter, time, identity)?;
        self.live_notes_open =
            HeldNoteCount::measured(self.live_notes_open.get().saturating_sub(1));
        Ok(())
    }

    /// Admit one bounded release operation for this stream's immutable live plan.
    /// Deferred voice stealing is deliberately outside this group API.
    pub fn offer_release_group(
        &mut self,
        store: &mut crate::ingress::PerformanceIngress,
        at: SampleTime,
        identities: &[NoteIdentity],
        cause: crate::ingress::ReleaseCause,
    ) -> Result<(), crate::ingress::IngressRefused> {
        self.latch_store(store)?;
        store.offer_release_group(&mut self.minter, at, identities, cause)?;
        let count = u32::try_from(identities.len())
            .map_err(|_| crate::ingress::IngressRefused::ReleaseGroup)?;
        self.live_notes_open =
            HeldNoteCount::measured(self.live_notes_open.get().saturating_sub(count));
        Ok(())
    }
}
