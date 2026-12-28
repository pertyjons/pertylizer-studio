//! The render loop: the only code in this crate that runs on the audio thread.
//!
//! Nothing here may allocate, lock, perform I/O, log, or panic. Every buffer it touches
//! was allocated by `PreparedRenderer::prepare`, the event scratch is preallocated to
//! the capacity admission approved, and the one sort it performs is in place over that
//! scratch. `tests/render_loop_purity.rs` reads this file and fails on the constructs
//! that would break any of those rules; the counting-allocator test covers the
//! allocation half behaviourally.
//!
//! Keeping it in its own file is what makes the check meaningful: `prepare` legitimately
//! allocates, and a scan over one file holding both could only ever be a scan with
//! exceptions.

use super::NoteEdge;
use super::{
    AudioBlockMut, DueEvent, EventPayload, PendingCounts, PreparedRenderer, Renderer,
    ResolvedTarget, TimedEvents,
};
use crate::diagnostics::RenderError;
use crate::node::kernels;
use crate::node::kernels::TimedControl;
use crate::plan::{ControlRate, PlanOp};
use crate::time::QuantumOffset;
use crate::time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, TimeSource};

impl AudioBlockMut<'_> {
    /// Render a parallel owner into scratch using the same leading input frames.
    #[cfg(feature = "simulated-ingress")]
    pub(crate) fn with_scratch<'b>(
        &'b self,
        scratch: &'b mut [f32],
        frames: usize,
    ) -> Result<AudioBlockMut<'b>, RenderError> {
        let len = scratch.len();
        let mut block = AudioBlockMut::new(scratch, frames, self.layout)?;
        if let Some(input) = self.input {
            block.input = Some(input.get(..len).ok_or(RenderError::InputBufferShape {
                samples: input.len(),
                needed: len,
            })?);
        }
        Ok(block)
    }

    /// Checked subrange for the authored owner's bounded Q-sized subcalls.
    pub(crate) fn window(&mut self, start: usize, frames: usize) -> Option<AudioBlockMut<'_>> {
        let channels = self.layout.channels();
        let begin = start.checked_mul(channels)?;
        let end = start.checked_add(frames)?.checked_mul(channels)?;
        Some(AudioBlockMut {
            input: self.input.and_then(|input| input.get(begin..end)),
            samples: self.samples.get_mut(begin..end)?,
            frames,
            layout: self.layout,
        })
    }
}

impl PreparedRenderer {
    /// Seed only rows a compiled activation is allowed to restore in a mixed renderer.
    /// Ordinary renderers retain the exclusive whole-table rule.
    pub(crate) fn seed_for_adoption(&mut self) {
        if let Some(partition) = &self.mixed_partition {
            for row in partition.compiled_rows() {
                if let Some(slot) = self.parameter_slots.get_mut(row.index()) {
                    slot.seed();
                }
            }
        } else {
            for slot in &mut self.parameter_slots {
                slot.seed();
            }
        }
        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.observe_rehearsal_seeds();
    }

    /// Recheck either an admitted mixed span or a zero-only exclusive gate span.
    /// Logical preparation markers never execute. Both scopes are checked against
    /// this renderer and the actual first physical instance and group bounds.
    fn scoped_target(
        &self,
        restore: crate::render::ScopedParameterRestore,
    ) -> Option<ResolvedTarget> {
        if restore.crossing_note().is_some() {
            return None;
        }
        let slot = restore.slot();
        if restore.is_exclusive_gate() {
            if self.mixed_partition.is_some() || slot.plan() != self.plan.id() {
                return None;
            }
            let target = self.plan.parameter_targets().get(slot.index())?;
            if !matches!(target.rate, ControlRate::Sample)
                || !self
                    .plan
                    .is_first_physical_instance(target, self.instance_of(target.node.index()))
            {
                return None;
            }
            let first = usize::try_from(restore.instances().first()).ok()?;
            let rows = usize::try_from(restore.instances().count()).ok()?;
            if rows == 0
                || first.checked_add(rows)? > usize::try_from(target.instances.get()).ok()?
            {
                return None;
            }
            let absolute = slot.index().checked_add(first)?;
            let end = absolute.checked_add(rows)?;
            if end > self.plan.parameter_targets().len() || end > self.parameter_slots.len() {
                return None;
            }
            return Some(ResolvedTarget {
                slot: absolute,
                rows,
            });
        }
        let partition = self.mixed_partition.as_ref()?;
        if partition.plan_id() != self.plan.id() || slot.plan() != self.plan.id() {
            return None;
        }
        let groups = partition.restoration_groups();
        let group = groups
            .binary_search_by_key(&slot.index(), |group| group.parameter().index())
            .ok()
            .and_then(|index| groups.get(index))?;
        if group.parameter() != slot || group.instances() != restore.instances() {
            return None;
        }
        let first = usize::try_from(restore.instances().first()).ok()?;
        let rows = usize::try_from(restore.instances().count()).ok()?;
        let target = self.plan.parameter_targets().get(slot.index())?;
        if target.controller != restore.controller().is_some() {
            return None;
        }
        let instances = usize::try_from(target.instances.get()).ok()?;
        if rows == 0 || first.checked_add(rows)? > instances {
            return None;
        }
        let absolute = slot.index().checked_add(first)?;
        let end = absolute.checked_add(rows)?;
        if end > self.plan.parameter_targets().len() || end > self.parameter_slots.len() {
            return None;
        }
        Some(ResolvedTarget {
            slot: absolute,
            rows,
        })
    }

    pub(crate) fn note_context(
        &self,
        node: crate::plan::NodeSlot,
    ) -> Option<([f32; perty_script::MAX_SOURCES], bool)> {
        match self.node_states.get(node.index()) {
            Some(crate::node::kernels::NodeState::Script {
                captured,
                captured_once,
                ..
            }) => Some((*captured, *captured_once)),
            _ => None,
        }
    }

    /// Silence the output and end the epoch.
    ///
    /// ADR-0021 part 3's shape, shared by the two terminal faults: output silence,
    /// both carries invalidated, `needs_reprepare` published, nothing allocated.
    fn fault(&mut self, output: &mut AudioBlockMut<'_>) {
        output.samples.fill(0.0);
        self.carry_frames = 0;
        self.output_carry.fill(0.0);
        self.input_frames = 0;
        self.input_offset = 0;
        self.input_carry.fill(0.0);
        self.diagnostics.set_needs_reprepare();
    }

    /// Take ADR-0046 clause 7's terminal response from outside the render loop.
    ///
    /// The publication arbiter detects a share overrun or an over-full batch *before* the
    /// renderer is called, so the response has to be reachable from there. It is the same
    /// [`Self::fault`] the loop's own two terminal cases take, exposed to the crate rather
    /// than duplicated: a second implementation of "end the stream" is exactly how the two
    /// would drift.
    ///
    /// The counter is not decoration. Clause 7 asks the terminal response to increment an
    /// **attributable** counter, because a stream that ended for a contract violation and
    /// one that ended for any other reason are indistinguishable without it — and the
    /// violation is the only one of the two a producer can be told to fix.
    ///
    /// After this the epoch is over. `render`'s first check returns
    /// [`RenderError::NeedsReprepare`] and silences every later callback.
    pub(crate) fn terminal_fault(&mut self, output: &mut AudioBlockMut<'_>) {
        self.diagnostics.count_publication_fault();
        self.fault(output);
    }

    /// End a private mixed rehearsal for a non-publication terminal cause.
    /// The owner retains the exact cause and silences the complete callback.
    #[allow(dead_code)] // Private mixed rendering is not exposed to production.
    pub(crate) fn terminal_mixed_fault(&mut self, output: &mut AudioBlockMut<'_>) {
        self.fault(output);
    }

    /// The exclusive loop owner retains the exact terminal cause in its status.
    pub(crate) fn terminal_loop_fault(
        &mut self,
        output: &mut AudioBlockMut<'_>,
        fault: crate::looping::LoopFault,
    ) {
        if matches!(fault, crate::looping::LoopFault::Publication(_)) {
            self.diagnostics.count_publication_fault();
        }
        self.fault(output);
    }

    pub(crate) fn terminal_producer_fault(
        &mut self,
        output: &mut AudioBlockMut<'_>,
        class: crate::publish::ProducerClass,
    ) {
        match class {
            crate::publish::ProducerClass::Internal => {
                self.diagnostics.count_internal_producer_fault()
            }
            crate::publish::ProducerClass::AuthoredRuntime => {
                self.diagnostics.count_authored_source_fault()
            }
            _ => self.diagnostics.count_publication_fault(),
        }
        self.fault(output);
    }

    /// Attribute an authored source's fault without mislabelling other causes
    /// as publication overruns. Publication failures contribute to both named counters.
    pub(crate) fn terminal_authored_fault(
        &mut self,
        output: &mut AudioBlockMut<'_>,
        fault: crate::authored::AuthoredFault,
    ) {
        self.diagnostics.count_authored_source_fault();
        if fault == crate::authored::AuthoredFault::Publication {
            self.diagnostics.count_publication_fault();
        }
        self.fault(output);
    }

    /// The same terminal response for an activation displacement that leaves engine time.
    ///
    /// **Its own counter**, because publication did not fail — the condition is detected
    /// before a window is even opened, and reporting it as a publication fault would tell a
    /// reader to look for a share overrun that never happened. An independent review found
    /// the misattribution. The counter is attributable for the reason clause 7 gives, and
    /// the condition is terminal because the shift is fixed at adoption and the event is
    /// fixed in the list: nothing a caller can do clears it.
    pub(crate) fn terminal_displacement_fault(&mut self, output: &mut AudioBlockMut<'_>) {
        self.diagnostics.count_displacement_fault();
        self.fault(output);
    }

    /// Adopt an activation at `effective`, which must be a quantum boundary at or after the
    /// clock.
    ///
    /// ADR-0050 clause 3: **an infallible move**. Everything that can refuse happened at the
    /// offer, so there is no branch here that can fail — a refusal discovered at the boundary
    /// would have to roll back a partly applied state set or fault the stream, and the atomic
    /// set exists to avoid the first while the second would turn a caller mistake into a
    /// terminal fault.
    ///
    /// Two things move: the anchor, which every quantum's plan position is derived from, and
    /// the notes the replaced producers are sounding. Neither carry is touched (clause 2):
    /// the output carry holds audio for engine samples strictly before the clock, and
    /// `effective` is at or after it, so that audio was rendered under the mapping that was
    /// in force when it was rendered.
    ///
    /// The mass release is clause 5's, and its registry half is here. It ends what is
    /// **sounding**; the allocator's own set is different and the control handled it before
    /// this candidate was stamped. Scoping the clear to a producer range is safe because the
    /// incoming schedule's events have reached no render call yet — not because of any order
    /// inside a call, which is a claim an earlier revision of this contract made and which is
    /// false.
    pub(crate) fn adopt(
        &mut self,
        activation: &mut crate::transport::TransportActivation,
        effective: SampleTime,
        late: bool,
        cursor: usize,
        shift: crate::time::FrameCount,
    ) {
        // The scalars of clause 3's atomic set, which have no storage to be swapped into.
        // Taken before the anchor moves, because the anchor is one of them.
        activation.retired = Some(crate::transport::RetiredState {
            anchor: self.anchor,
            cursor,
            shift,
        });
        self.anchor = crate::time::StreamAnchor::new(effective, activation.position);
        // Clause 1's lateness, decided by the caller from `requested < clock` at the call
        // that adopts. **Not** `effective > requested`, which is true of every request that
        // does not land on a quantum boundary and would make the counter report snapping.
        if late {
            self.diagnostics.count_late_activation();
        }

        // `SOUND-INV-024`: an activation never ramps. The ordinary catch-up writes every
        // prepared target; a mixed catch-up will write only the compiled partition's
        // rows. Seed exactly that scope so a skipped live row's next write still ramps.
        self.seed_for_adoption();

        self.adoption_gate_len = 0;
        for index in 0..activation.producers.len() {
            let Some(producer) = activation.producers.get(index).copied() else {
                break;
            };
            // **No range lookup here.** `note_producers` omits the empty producers off-thread,
            // which is what bounds this walk by the admitted identity span rather than by the
            // declaration count. A defensive re-check kept here indexed the range table by
            // the loop counter — and once the list is compacted that counter is a *position*,
            // not a `ProducerId`, so it could read a different producer's range and skip a
            // real release, leaving that producer's notes sounding across the activation. An
            // independent review found it. One authority on the scope is the fix; a second
            // one that has to be kept in step is how they come to disagree.
            let ended = self.live_notes.release_all(
                crate::identity::ReleaseScope::Producer(producer),
                &mut activation.ended,
            );
            self.queue_ended_notes(&activation.ended, ended);
            self.queue_sampler_cuts(producer);
        }
    }

    fn queue_sampler_cuts(&mut self, producer: crate::identity::ProducerId) {
        if self.plan.compiled_note_producer() != Some(producer) {
            return;
        }
        let Some(span) = self.live_notes.producer_range(producer) else {
            return;
        };
        for row in 0..self.plan.parameter_targets().len() {
            let Some(context) = self.plan.sampler_cut_for_row(row) else {
                continue;
            };
            let Some(target) = self.plan.parameter_targets().get(row) else {
                continue;
            };
            let Some(instance) = self
                .instance_of(target.node.index())
                .and_then(|index| u32::try_from(index).ok())
            else {
                continue;
            };
            if !span.indices().contains(&instance) {
                continue;
            }
            let (Some(action), Some(slot)) = (
                self.adoption_gates.get_mut(self.adoption_gate_len),
                self.adoption_gate_slots.get_mut(self.adoption_gate_len),
            ) else {
                break;
            };
            *action = TimedControl::sampler(QuantumOffset::ZERO, context);
            *slot = row;
            self.adoption_gate_len = self.adoption_gate_len.saturating_add(1);
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage.adoption_gates(self.adoption_gate_len);
        }
    }

    /// Queue the gate and trigger writes for notes a producer release already ended.
    /// The caller owns the bounded ended storage and has checked its scope.
    fn queue_ended_notes(
        &mut self,
        ended_notes: &[Option<crate::identity::EndedNote>],
        ended: crate::quantities::HeldNoteCount,
    ) {
        let mut reported = 0_u32;
        while reported < ended.get() {
            let Some(Some(note)) = ended_notes.get(reported as usize).copied() else {
                break;
            };
            reported = reported.saturating_add(1);
            let Some(target) = self.plan.note_targets().get(note.note.index()).copied() else {
                continue;
            };

            for voice in self.performance_span(note.note, note.index) {
                if target.delivery == crate::plan::NoteGateDelivery::ScalarGate {
                    let Some(slot) = self.adoption_gates.get_mut(self.adoption_gate_len) else {
                        break;
                    };
                    *slot = TimedControl::parameter(
                        crate::time::QuantumOffset::ZERO,
                        target.control,
                        crate::quantities::ParameterValue::ZERO,
                    );
                    let Some(row) = self.voice_row(target.parameter.index(), voice) else {
                        continue;
                    };
                    self.adoption_gate_len = self.adoption_gate_len.saturating_add(1);
                    #[cfg(feature = "mixed-transfer-rehearsal")]
                    self.rehearsal_usage.adoption_gates(self.adoption_gate_len);
                    if let Some(entry) =
                        self.adoption_gate_slots.get_mut(self.adoption_gate_len - 1)
                    {
                        *entry = row;
                    }
                }
                // ADR-0026: the boundary release lowers the note's trigger destinations
                // beside its gate, so a sampler does not play on across a seek its
                // envelope was cut at. Sized with the gates: a note's width per identity.
                for position in 0..self.plan.note_magnitudes_of(note.note).len() {
                    let Some(magnitude) = self
                        .plan
                        .note_magnitudes_of(note.note)
                        .get(position)
                        .copied()
                    else {
                        break;
                    };
                    if magnitude.magnitude != crate::node::NoteMagnitude::Trigger {
                        continue;
                    }
                    let Some(slot) = self.adoption_gates.get_mut(self.adoption_gate_len) else {
                        break;
                    };
                    *slot = TimedControl::parameter(
                        crate::time::QuantumOffset::ZERO,
                        magnitude.control,
                        crate::quantities::ParameterValue::ZERO,
                    );
                    let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                        continue;
                    };
                    self.adoption_gate_len = self.adoption_gate_len.saturating_add(1);
                    #[cfg(feature = "mixed-transfer-rehearsal")]
                    self.rehearsal_usage.adoption_gates(self.adoption_gate_len);
                    if let Some(entry) =
                        self.adoption_gate_slots.get_mut(self.adoption_gate_len - 1)
                    {
                        *entry = row;
                    }
                }
            }
        }
    }

    /// Preflight and end only the sounding compiled occurrences of a bound mixed renderer.
    /// All target, span and queue checks happen before the registry is changed. The
    /// bound mixed audio half owns the preallocated `ended_notes` passed by its private
    /// adoption step. A mixed schedule must publish complete scoped restoration in
    /// that boundary quantum: seeding marks every compiled row, while the queued
    /// release writes only gate and trigger rows. A mark left for a later ordinary
    /// write would make that write step instead of ramp. This helper alone grants
    /// no activation path.
    pub(crate) fn release_mixed_compiled_boundary(
        &mut self,
        producer: crate::identity::ProducerId,
        ended_notes: &mut [Option<crate::identity::EndedNote>],
    ) -> Result<crate::quantities::HeldNoteCount, crate::render::MixedBoundaryReleaseError> {
        let released = self.end_mixed_compiled_producer(producer, ended_notes)?;
        // SOUND-INV-024: the boundary ends compiled controls without a ramp. On a
        // bound mixed renderer this seeds only compiled rows, leaving live ramps intact.
        self.seed_for_adoption();
        Ok(released)
    }

    /// A compiled-scoped Stop at the current quantum boundary: the same preflighted
    /// release, but it seeds only the gate and trigger rows its queued writes spend in
    /// this quantum. No compiled row keeps a mark, so the Stop leaves no restoration
    /// obligation and no later ordinary write steps instead of ramping. Live rows, the
    /// anchor and both carries are untouched.
    pub(crate) fn stop_mixed_compiled_boundary(
        &mut self,
        producer: crate::identity::ProducerId,
        effective: SampleTime,
        ended_notes: &mut [Option<crate::identity::EndedNote>],
    ) -> Result<crate::quantities::HeldNoteCount, crate::render::MixedBoundaryReleaseError> {
        if effective != self.clock {
            return Err(crate::render::MixedBoundaryReleaseError::ClockMismatch {
                clock: self.clock,
                offered: effective,
            });
        }
        let released = self.end_mixed_compiled_producer(producer, ended_notes)?;
        for index in 0..self.adoption_gate_len {
            let Some(row) = self.adoption_gate_slots.get(index).copied() else {
                break;
            };
            if let Some(slot) = self.parameter_slots.get_mut(row) {
                slot.seed();
            }
        }
        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.observe_rehearsal_seeds();
        Ok(released)
    }

    /// The preflight, registry release and queued gate and trigger writes shared by
    /// adoption and Stop. It seeds nothing; each caller marks the scope it writes.
    fn end_mixed_compiled_producer(
        &mut self,
        producer: crate::identity::ProducerId,
        ended_notes: &mut [Option<crate::identity::EndedNote>],
    ) -> Result<crate::quantities::HeldNoteCount, crate::render::MixedBoundaryReleaseError> {
        use crate::render::MixedBoundaryReleaseError as Refused;

        let partition = self.mixed_partition.as_ref().ok_or(Refused::Unbound)?;
        let expected = partition.compiled_producer();
        if producer != expected {
            return Err(Refused::WrongProducer {
                expected,
                offered: producer,
            });
        }
        if self.adoption_gate_len != 0 {
            return Err(Refused::PendingBoundary);
        }
        let compiled_span = partition.spans().0;
        if ended_notes.len() < compiled_span.indices().len() {
            return Err(Refused::EndedStorage);
        }
        let count = self
            .live_notes
            .preview_producer(producer, ended_notes)
            .ok_or(Refused::EndedStorage)?;
        let mut needed = 0_usize;
        for index in 0..count.get() as usize {
            let Some(Some(note)) = ended_notes.get(index).copied() else {
                return Err(Refused::EndedStorage);
            };
            if note.note.plan() != self.plan.id() || !compiled_span.contains(note.index) {
                return Err(Refused::UnboundTarget { note: note.note });
            }
            let Some(target) = self.plan.note_targets().get(note.note.index()) else {
                return Err(Refused::UnboundTarget { note: note.note });
            };

            for voice in self.performance_span(note.note, note.index) {
                let Some(gate_row) = self.voice_row(target.parameter.index(), voice) else {
                    return Err(Refused::UnboundTarget { note: note.note });
                };
                let gate_row = crate::plan::ParameterRow::new(self.plan.id(), gate_row);
                if partition.compiled_rows().binary_search(&gate_row).is_err() {
                    return Err(Refused::UnboundTarget { note: note.note });
                }
                if target.delivery == crate::plan::NoteGateDelivery::ScalarGate {
                    needed = needed.checked_add(1).ok_or(Refused::GateStorage {
                        needed: usize::MAX,
                        available: self.adoption_gates.len(),
                    })?;
                }
                for magnitude in self.plan.note_magnitudes_of(note.note) {
                    if magnitude.magnitude != crate::node::NoteMagnitude::Trigger {
                        continue;
                    }
                    let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                        return Err(Refused::UnboundTarget { note: note.note });
                    };
                    let row = crate::plan::ParameterRow::new(self.plan.id(), row);
                    if partition.compiled_rows().binary_search(&row).is_err() {
                        return Err(Refused::UnboundTarget { note: note.note });
                    }
                    needed = needed.checked_add(1).ok_or(Refused::GateStorage {
                        needed: usize::MAX,
                        available: self.adoption_gates.len(),
                    })?;
                }
            }
        }
        needed = needed
            .checked_add(self.control_fill.len())
            .ok_or(Refused::GateStorage {
                needed: usize::MAX,
                available: self.adoption_gates.len(),
            })?;
        let available = self
            .adoption_gates
            .len()
            .min(self.adoption_gate_slots.len());
        if needed > available {
            return Err(Refused::GateStorage { needed, available });
        }
        let released = self.live_notes.release_all(
            crate::identity::ReleaseScope::Producer(producer),
            ended_notes,
        );
        self.queue_ended_notes(ended_notes, released);
        self.queue_sampler_cuts(producer);
        Ok(released)
    }

    /// End the compiled partition and move the musical anchor as one boundary step.
    /// The release preflight runs before either state change; after it succeeds, moving
    /// the anchor cannot fail. The return gives the old anchor to the schedule owner,
    /// which must retain it with the retired event list. The caller must publish the
    /// complete scoped restoration in this quantum, before any destination suffix edge.
    pub(crate) fn adopt_mixed_compiled_boundary(
        &mut self,
        producer: crate::identity::ProducerId,
        effective: SampleTime,
        position: PlanPosition,
        ended_notes: &mut [Option<crate::identity::EndedNote>],
    ) -> Result<crate::render::MixedBoundaryAdopted, crate::render::MixedBoundaryReleaseError> {
        if effective != self.clock {
            return Err(crate::render::MixedBoundaryReleaseError::ClockMismatch {
                clock: self.clock,
                offered: effective,
            });
        }
        let retired_anchor = self.anchor;
        let released = self.release_mixed_compiled_boundary(producer, ended_notes)?;
        self.anchor = crate::time::StreamAnchor::new(effective, position);
        Ok(crate::render::MixedBoundaryAdopted {
            released,
            retired_anchor,
        })
    }

    /// How many quanta a call for `frames` frames will render.
    ///
    /// Public because a caller has to know it: Phase 1's event span covers the quanta
    /// the call renders, and the carry means that is not simply `frames / Q`. The
    /// scheduler that would work this out for the caller is Phase 3's.
    pub const fn quanta_needed_for(&self, frames: usize) -> usize {
        if self.carry_frames >= frames {
            0
        } else {
            (frames - self.carry_frames).div_ceil(QUANTUM_FRAMES as usize)
        }
    }

    /// Resolve the span into [`Self::event_scratch`], or reject the call.
    ///
    /// Nothing is committed until this returns: the counters it would move are
    /// accumulated locally, so a rejected call leaves the renderer exactly as it was.
    fn resolve_events(
        &mut self,
        events: TimedEvents<'_>,
        quanta: usize,
    ) -> Result<PendingCounts, RenderError> {
        // Bounded work first. Every later branch may `continue`, so without this the
        // audio thread's work would be a function of what the producer sent rather than
        // of a declared capacity.
        let presented = events.as_slice().len();
        let admissible = self.event_scratch.len();
        if presented > admissible {
            return Err(RenderError::EventSpanTooLarge {
                presented,
                admissible,
            });
        }

        self.scratch_len = 0;
        self.quantum_counts.fill(0);
        let mut pending = PendingCounts::default();

        let first_quantum = self.clock.quantum_index();
        // With no quantum to render, there is no quantum an event could belong to.
        let last_quantum = first_quantum.saturating_add(quanta.max(1) as u64) - 1;
        let capacity = self.plan.max_events_per_quantum().get();

        for (index, event) in events.as_slice().iter().enumerate() {
            let envelope = event.envelope();

            // ADR-0032 clause 20: an event from another epoch is discarded and
            // counted, never interpreted in this one.
            if envelope.epoch() != self.epoch {
                pending.stale_epoch = pending.stale_epoch.saturating_add(1);
                continue;
            }

            // A slot from another plan is the same class of thing as a stale epoch, and
            // is filtered here for the same reason: after a plan swap, in-flight events
            // are *ordinary*. Recognising them later, in `apply`, would let five of them
            // in one quantum fail the call against a capacity of four — turning the
            // documented post-swap case into a render failure.
            let foreign = match event.payload() {
                EventPayload::ReleaseGroup(group) => group
                    .identities()
                    .any(|identity| identity.table() != self.live_notes.id()),
                EventPayload::RestoreController(restore) => {
                    restore.slot.parameter().plan() != self.plan.id()
                }
                EventPayload::Controller(change) => {
                    change.slot().parameter().plan() != self.plan.id()
                }
                EventPayload::SetParameter { slot, .. } => slot.plan() != self.plan.id(),
                EventPayload::ScopedRestore(restore) => self.scoped_target(restore).is_none(),
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::On { slot, .. },
                } => identity.table() != self.live_notes.id() || slot.plan() != self.plan.id(),
                // Releases and expression carry identity alone. A note-on also carries
                // a prospective target, whose plan must agree before registry admission.
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::Off,
                }
                | EventPayload::Fade { identity, .. }
                | EventPayload::Reset { identity }
                | EventPayload::Expression { identity, .. }
                | EventPayload::Bend { identity, .. } => identity.table() != self.live_notes.id(),
            };
            if foreign {
                pending.foreign_slot = pending.foreign_slot.saturating_add(1);
                continue;
            }

            let write = match event.payload() {
                EventPayload::SetParameter { slot, value } => {
                    Some((slot, value != crate::quantities::ParameterValue::ZERO))
                }
                EventPayload::Controller(change) => Some((change.slot().parameter(), true)),
                EventPayload::RestoreController(restore) => Some((restore.slot.parameter(), true)),
                EventPayload::ScopedRestore(restore) => Some((
                    restore.slot(),
                    restore.controller().is_some()
                        || restore.value() != crate::quantities::ParameterValue::ZERO,
                )),
                _ => None,
            };
            if let Some((slot, nonzero)) = write
                && nonzero
                && self
                    .plan
                    .parameter_targets()
                    .get(slot.index())
                    .is_some_and(|target| {
                        target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                    })
            {
                return Err(RenderError::NoteContextWrite { slot });
            }

            // **The forward horizon is no longer evaluated here.** `HOST-INV-013` says it is
            // evaluated exactly once, at the boundary admitting into bounded source storage,
            // and the maintainer settled on 2026-09-01 that the boundary is
            // `PerformanceIngress::admit` rather than this loop. Four ways of having both
            // sites were tried in the ingress slice and each was refused by independent
            // review; a merge-gate review then found that keeping only *this* one cannot
            // work, because the drain releases an entry only once the publication reaches it,
            // so a far-future event never arrives here while it is still far-future.
            //
            // The accepted cost is stated rather than implied: a caller-assembled span whose
            // events carry ingress provenance now meets only the span check. It is still
            // bounded — an event outside the callback's window has no row to land in — but it
            // is not measured against the horizon.
            //
            // ADR-0032 clause 21 is unaffected and is why the check was never applied to
            // compiled provenance: a compiled list spans the whole piece, and measuring it
            // against a horizon meant for live input would reject most of a song.

            if envelope.source() == TimeSource::Arrival {
                pending.arrival_stamped = pending.arrival_stamped.saturating_add(1);
            }

            // ADR-0001 clause 16: an event whose timestamp falls in an
            // already-rendered quantum is late. It is clamped forward to the first
            // not-yet-rendered quantum boundary — which is where the clock stands —
            // and counted. The stamp itself is untouched.
            let position = if envelope.time() < self.clock {
                pending.late = pending.late.saturating_add(1);
                self.clock
            } else {
                envelope.time()
            };

            let quantum = position.quantum_index();
            if quantum < first_quantum || quantum > last_quantum || quanta == 0 {
                return Err(RenderError::EventOutsideCallSpan {
                    position: position.as_u64(),
                    event_quantum: quantum,
                    first_quantum,
                    last_quantum,
                });
            }

            let slot = (quantum - first_quantum) as usize;
            let tally =
                self.quantum_counts
                    .get_mut(slot)
                    .ok_or(RenderError::EventOutsideCallSpan {
                        position: position.as_u64(),
                        event_quantum: quantum,
                        first_quantum,
                        last_quantum,
                    })?;
            *tally = tally.saturating_add(1);
            if *tally > capacity {
                return Err(RenderError::QuantumEventOverflow {
                    quantum_index: quantum,
                    requested: *tally,
                    available: capacity,
                });
            }

            // The scratch is sized to `max_events_per_quantum` times the quanta a call can
            // render, so a full scratch means the per-quantum tally above should already
            // have refused. Refusing here as well is what keeps the write below a write
            // rather than a growth.
            let Some(slot) = self.event_scratch.get_mut(self.scratch_len) else {
                return Err(RenderError::QuantumEventOverflow {
                    quantum_index: quantum,
                    requested: capacity.saturating_add(1),
                    available: capacity,
                });
            };
            *slot = DueEvent {
                position,
                // Resolved below, once the whole span is in render order.
                resolved: crate::render::ResolvedEvent::Ordinary {
                    target: None,
                    note: None,
                },
                // Four billion events in one span is unreachable, and a saturated arrival
                // index only affects tie order among events at one position.
                arrival: u32::try_from(index).unwrap_or(u32::MAX),
                payload: event.payload(),
            };
            self.scratch_len += 1;
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage.payloads(self.scratch_len);
        }

        // Ascending render position, ties by arrival order. An in-place sort over the live
        // prefix of preallocated storage: the candidate set is bounded by a declared
        // capacity, which is what the real-time rule asks for — it constrains the work,
        // not the mechanism.
        if let Some(live) = self.event_scratch.get_mut(..self.scratch_len) {
            live.sort_unstable_by_key(|event| (event.position, event.arrival));
        }

        self.resolve_nodes(&mut pending)?;

        Ok(pending)
    }

    /// Apply every event at or before `boundary`, starting at `cursor`.
    ///
    /// Returns the new cursor. The scratch is sorted, so the due events are a prefix
    /// and no scan repeats work.
    fn apply_control_events(&mut self, boundary: SampleTime, cursor: usize) -> usize {
        let mut next = cursor;
        while next < self.scratch_len {
            let Some(event) = self.event_scratch.get(next) else {
                break;
            };
            if event.position > boundary {
                break;
            }
            let event = *event;
            self.apply_note_sources(event);
            self.apply(event.payload);
            next += 1;
        }
        next
    }

    fn played_note(
        event: DueEvent,
    ) -> Option<(
        crate::identity::NoteIdentity,
        crate::plan::NoteSlot,
        crate::quantities::MidiNote,
        crate::quantities::Velocity,
        bool,
    )> {
        match event.payload {
            EventPayload::Note {
                identity,
                edge:
                    NoteEdge::On {
                        slot,
                        key,
                        velocity,
                        ..
                    },
            } => Some((identity, slot, key, velocity, true)),
            EventPayload::Expression {
                identity,
                expression: crate::controller::NoteExpression::Legato { key, velocity, .. },
            } => Some((identity, event.note_of()?, key, velocity, false)),
            _ => None,
        }
    }

    /// Apply a note's source values at this boundary, using the occurrence resolved once
    /// before the quantum passes. Sample-positioned magnitudes use the other collection.
    fn apply_note_sources(&mut self, event: DueEvent) {
        let (identity, slot, note, expression) =
            if let Some((identity, slot, key, velocity, attack)) = Self::played_note(event) {
                (identity, slot, Some((key, velocity, attack)), None)
            } else if let EventPayload::Expression {
                identity,
                expression,
            } = event.payload
                && let Some(slot) = event.note_of()
            {
                (identity, slot, None, Some(expression))
            } else {
                return;
            };

        for voice in self.performance_span(slot, identity.index()) {
            for index in 0..self.plan.note_magnitudes_of(slot).len() {
                let Some(target) = self.plan.note_magnitudes_of(slot).get(index).copied() else {
                    break;
                };
                let crate::node::NoteMagnitude::Source(source) = target.magnitude else {
                    continue;
                };
                let value = if let Some((key, velocity, attack)) = note {
                    if !attack
                        && !matches!(
                            source,
                            crate::controller::NoteSource::Velocity
                                | crate::controller::NoteSource::NoteNumber
                        )
                    {
                        continue;
                    }
                    self.plan.magnitude_value(&target, key, velocity)
                } else {
                    expression.and_then(|value| value.control_value(source))
                };
                let Some(value) = value else {
                    continue;
                };
                let Some(row) = self.voice_row(target.parameter.index(), voice) else {
                    continue;
                };
                if let Some(composed) = self.parameter_slots.get_mut(row) {
                    let _ = composed.write_override(value);
                }
            }
        }
    }

    fn apply(&mut self, payload: EventPayload) {
        match payload {
            // Note-source effects were applied by apply_note_sources. Gate, pitch, bend,
            // fade and reset effects belong to the sample-positioned collection.
            EventPayload::ReleaseGroup(_)
            | EventPayload::Expression { .. }
            | EventPayload::Note { .. }
            | EventPayload::Fade { .. }
            | EventPayload::Reset { .. }
            | EventPayload::Bend { .. } => {}
            EventPayload::RestoreController(restore) => {
                let slot = restore.slot.parameter();
                let Some(target) = self.plan.parameter_targets().get(slot.index()) else {
                    return;
                };
                for row in
                    slot.index()..slot.index().saturating_add(target.instances.get() as usize)
                {
                    if let Some(composed) = self.parameter_slots.get_mut(row) {
                        let _ = composed.restore(restore.override_value, restore.controller);
                    }
                }
            }
            EventPayload::ScopedRestore(restore) => {
                let Some(target) = self.scoped_target(restore) else {
                    return;
                };
                let Some(group) = self.plan.parameter_targets().get(restore.slot().index()) else {
                    return;
                };
                if restore.controller().is_none() && matches!(group.rate, ControlRate::Sample) {
                    return;
                }
                for row in target.slot..target.slot + target.rows {
                    if let Some(composed) = self.parameter_slots.get_mut(row) {
                        if let Some(controller) = restore.controller() {
                            let _ = composed.restore(restore.value(), controller);
                        } else {
                            let _ = composed.write_override(restore.value());
                        }
                    }
                }
            }
            EventPayload::Controller(change) => {
                let slot = change.slot().parameter();
                let Some(target) = self.plan.parameter_targets().get(slot.index()) else {
                    return;
                };
                for row in
                    slot.index()..slot.index().saturating_add(target.instances.get() as usize)
                {
                    if let Some(composed) = self.parameter_slots.get_mut(row) {
                        let _ = composed.control(change.value());
                    }
                }
            }
            EventPayload::SetParameter { slot, value } => {
                // A slot indexes **one** plan's target table, and one from another plan
                // was already refused and counted during resolution — before it could
                // reach a capacity check. Nothing that arrives here belongs to another
                // plan.
                let Some(target) = self.plan.parameter_targets().get(slot.index()).copied() else {
                    return;
                };
                if matches!(target.rate, ControlRate::Sample) {
                    return;
                }
                // `SOUND-INV-023`: an override-layer write, composed through the slot —
                // the modulation in force stays in force — and `SOUND-INV-024`: the
                // resolved value is the slot's new target, which its segment reaches over
                // the declared policy and the kernel reads per frame from the slot's
                // buffer. Nothing is written to node state here; the state no longer
                // carries a quantum-rate control at all. `P06-S001`: the write fans out
                // over the parameter's group, one row per voice instance.
                let rows = target.instances.get() as usize;
                for row in slot.index()..slot.index().saturating_add(rows) {
                    if let Some(composed) = self.parameter_slots.get_mut(row) {
                        let _ = composed.write_override(value);
                    }
                }
            }
        }
    }

    /// Group this quantum's sample-positioned control changes by the node they move.
    ///
    /// ADR-0001 clause 14 in one pass. `cursor` walks [`Self::event_scratch`] — which
    /// [`Self::resolve_events`] left sorted by `(position, arrival)` — and advances
    /// monotonically across the quanta of one call, so the total work is linear in the
    /// span rather than quadratic in it. Every admitted position is at or after the call's
    /// first quantum boundary, because a late one was already clamped forward to the
    /// clock, and the clock only ever stands on a boundary.
    ///
    /// A counting sort rather than a second sort of the scratch: the events arrive in
    /// position order and are needed in node order, and counting is what turns one into
    /// the other by index alone. It also removes any dependence on the order node slots
    /// appear in the schedule, which is an invariant of lowering rather than of the plan.
    fn collect_timed_controls(&mut self, cursor: &mut usize) {
        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.rehearsal_usage.begin_controls();
        self.control_starts.fill(0);
        self.control_fill.fill(0);
        self.count_internal_controls();

        // `SOUND-INV-027`: a modulated sample-positioned row hands its composed value to the
        // quantum's first frame as one control, every quantum — the only path a value has
        // to such a kernel. Counted with the quantum's own changes, as the gate-downs are.
        if self.has_modulated_sample_rows {
            for row in 0..self.parameter_slots.len() {
                if let Some(node) = self.modulated_sample_row_node(row)
                    && let Some(count) = self.control_starts.get_mut(node + 1)
                {
                    #[cfg(feature = "mixed-transfer-rehearsal")]
                    self.rehearsal_usage.require_representable_add(*count, 1);
                    *count = count.saturating_add(1);
                }
            }
        }

        // An adopted activation's gate-downs belong to the quantum at its boundary, which is
        // this one: adoption runs between renderer calls, so the first collection after it is
        // the first quantum the new mapping governs. They are counted with the quantum's own
        // changes so that the prefix sum sizes every node's run once.
        for index in 0..self.adoption_gate_len {
            let Some(slot) = self.adoption_gate_slots.get(index).copied() else {
                break;
            };
            let Some(node) = self.slot_node(slot) else {
                continue;
            };
            if let Some(count) = self.control_starts.get_mut(node + 1) {
                #[cfg(feature = "mixed-transfer-rehearsal")]
                self.rehearsal_usage.require_representable_add(*count, 1);
                *count = count.saturating_add(1);
            }
        }

        let Ok(end) = self.clock.checked_add(FrameCount::QUANTUM) else {
            // The clock is one quantum from exhausting, so this call is about to fail on
            // the advance. Nothing is collected, and the refusal happens where it can be
            // reported.
            return;
        };

        // Pass one: how many changes each node is due. The window is the same in both
        // passes, so the second cannot see an event the first did not count.
        let window = *cursor;
        let mut last = window;
        while let Some(event) = self.event_scratch.get(last) {
            if last >= self.scratch_len || event.position >= end {
                break;
            }
            last += 1;
            if let Some(target) = event.target() {
                // Counted at `node + 1`, so the prefix sum below turns the counts into
                // starts in place: entry `n` becomes where node `n`'s run begins. A write
                // that fans out over a group counts one per row (`P06-S001`).
                for row in target.slot..target.slot.saturating_add(target.rows) {
                    if let Some(node) = self.slot_node(row)
                        && let Some(count) = self.control_starts.get_mut(node + 1)
                    {
                        #[cfg(feature = "mixed-transfer-rehearsal")]
                        self.rehearsal_usage.require_representable_add(*count, 1);
                        *count = count.saturating_add(1);
                    }
                }
            }
            for released_index in 0..crate::ingress::RELEASE_GROUP_CAPACITY {
                let Some((identity, slot)) = event.release_target(released_index, self.plan.id())
                else {
                    continue;
                };

                for voice in self.performance_span(slot, identity.index()) {
                    if let Some(target) = self.gate_row(slot, voice)
                        && let Some(node) = self.slot_node(target.slot)
                        && let Some(count) = self.control_starts.get_mut(node + 1)
                    {
                        #[cfg(feature = "mixed-transfer-rehearsal")]
                        self.rehearsal_usage.require_representable_add(*count, 1);
                        *count = count.saturating_add(1);
                    }
                    for magnitude in self.plan.note_magnitudes_of(slot) {
                        if magnitude.magnitude == crate::node::NoteMagnitude::Trigger
                            && let Some(row) = self.voice_row(magnitude.parameter.index(), voice)
                            && let Some(node) = self.slot_node(row)
                            && let Some(count) = self.control_starts.get_mut(node + 1)
                        {
                            #[cfg(feature = "mixed-transfer-rehearsal")]
                            self.rehearsal_usage.require_representable_add(*count, 1);
                            *count = count.saturating_add(1);
                        }
                    }
                }
            }
            // `SOUND-INV-021`: a note-on is a gate **and** the magnitudes describing the
            // note it starts, so it is due more than one write — and they land on nodes
            // other than the gate's, which is why the count is per magnitude rather than a
            // multiple of the gate's. Counted in the same window as pass two writes in, so
            // the two cannot disagree about how much room a node's run needs.
            if let Some((identity, slot, _, _, attack)) = Self::played_note(*event) {
                for voice in self.performance_span(slot, identity.index()) {
                    for magnitude in self.plan.note_magnitudes_of(slot) {
                        if matches!(magnitude.magnitude, crate::node::NoteMagnitude::Source(_))
                            || (!attack
                                && magnitude.magnitude == crate::node::NoteMagnitude::Trigger)
                        {
                            continue;
                        }
                        if let Some(row) = self.voice_row(magnitude.parameter.index(), voice)
                            && let Some(node) = self.slot_node(row)
                            && let Some(count) = self.control_starts.get_mut(node + 1)
                        {
                            #[cfg(feature = "mixed-transfer-rehearsal")]
                            self.rehearsal_usage.require_representable_add(*count, 1);
                            *count = count.saturating_add(1);
                            if self
                                .plan
                                .parameter_targets()
                                .get(row)
                                .is_some_and(|target| {
                                    target.write_policy
                                        == crate::plan::ParameterWritePolicy::NoteContext
                                })
                            {
                                #[cfg(feature = "mixed-transfer-rehearsal")]
                                self.rehearsal_usage.require_representable_add(*count, 1);
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                }
            }
            match event.payload {
                // ADR-0058: a fade is one control per voice-sum step of the instance, a
                // reset one per instance step. Counted here so pass two has the room.
                EventPayload::Fade { identity, .. } => {
                    for instance in self.steal_instances(identity, event.note_of()) {
                        for position in 0..self.plan.sum_groups().len() {
                            let Some(slot) =
                                self.plan.group_instance_node(position, instance, true)
                            else {
                                continue;
                            };
                            let node = slot.index();
                            if let Some(count) = self.control_starts.get_mut(node + 1) {
                                #[cfg(feature = "mixed-transfer-rehearsal")]
                                self.rehearsal_usage.require_representable_add(*count, 1);
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                }
                EventPayload::Reset { identity } => {
                    for instance in self.steal_instances(identity, event.note_of()) {
                        for position in 0..self.plan.instance_groups().len() {
                            let Some(slot) =
                                self.plan.group_instance_node(position, instance, false)
                            else {
                                continue;
                            };
                            let node = slot.index();
                            if let Some(count) = self.control_starts.get_mut(node + 1) {
                                #[cfg(feature = "mixed-transfer-rehearsal")]
                                self.rehearsal_usage.require_representable_add(*count, 1);
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                }
                // A bend is one write per pitch destination of the occurrence's node, on the
                // occurrence's own rows; an orphan bend resolved to no node and writes nothing.
                // ADR-0026: a release writes the off edge to every trigger destination of
                // the note's scope, beside its gate.
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::Off,
                } => {
                    let Some(slot) = event.note_of() else {
                        continue;
                    };

                    for voice in self.performance_span(slot, identity.index()) {
                        for magnitude in self.plan.note_magnitudes_of(slot) {
                            if magnitude.magnitude != crate::node::NoteMagnitude::Trigger {
                                continue;
                            }
                            if let Some(row) = self.voice_row(magnitude.parameter.index(), voice)
                                && let Some(node) = self.slot_node(row)
                                && let Some(count) = self.control_starts.get_mut(node + 1)
                            {
                                #[cfg(feature = "mixed-transfer-rehearsal")]
                                self.rehearsal_usage.require_representable_add(*count, 1);
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                }
                EventPayload::Bend { identity, .. } => {
                    let Some(slot) = event.note_of() else {
                        continue;
                    };

                    for voice in self.performance_span(slot, identity.index()) {
                        for magnitude in self.plan.note_magnitudes_of(slot) {
                            if magnitude.magnitude != crate::node::NoteMagnitude::Pitch {
                                continue;
                            }
                            if let Some(row) = self.voice_row(magnitude.parameter.index(), voice)
                                && let Some(node) = self.slot_node(row)
                                && let Some(count) = self.control_starts.get_mut(node + 1)
                            {
                                #[cfg(feature = "mixed-transfer-rehearsal")]
                                self.rehearsal_usage.require_representable_add(*count, 1);
                                *count = count.saturating_add(1);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        *cursor = last;

        let mut running = 0_u32;
        for start in &mut self.control_starts {
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage
                .require_representable_add(running, *start);
            running = running.saturating_add(*start);
            *start = running;
        }

        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.rehearsal_usage.require_total(running);

        // The modulated rows' values first, at offset zero, composed by the pre-pass: a
        // positioned write later in the quantum composes with the same sum and lands after.
        if self.has_modulated_sample_rows {
            for row in 0..self.parameter_slots.len() {
                let (Some(node), Some(target), Some(composed)) = (
                    self.modulated_sample_row_node(row),
                    self.plan.parameter_targets().get(row).copied(),
                    self.parameter_slots.get(row),
                ) else {
                    continue;
                };
                let value = composed.current();
                self.push_node_control(node, QuantumOffset::ZERO, target.control, value);
            }
        }
        // Then the adoption gates, which also sit at offset zero, so a run comes out
        // ascending by offset. Every event in this quantum is at or after that boundary.
        for index in 0..self.adoption_gate_len {
            let (Some(slot), Some(gate)) = (
                self.adoption_gate_slots.get(index).copied(),
                self.adoption_gates.get(index).copied(),
            ) else {
                break;
            };
            if let Some(scalar) = gate.scalar() {
                self.push_timed_control(slot, gate.offset, scalar.value);
            } else if let kernels::NodeControlAction::Sampler(context) = gate.action
                && let Some(node) = self.slot_node(slot)
            {
                self.push_sampler_control(node, gate.offset, context);
            }
        }
        // Spent: they belong to the boundary quantum and to no other.
        self.adoption_gate_len = 0;

        // Pass two: each change written where its node's run has room. Within a node the
        // writes happen in the order the scratch holds them, which is ascending position,
        // so each run comes out ascending by offset without a second sort.
        let mut index = window;
        while index < last {
            let Some(event) = self.event_scratch.get(index).copied() else {
                break;
            };
            index += 1;
            for released_index in 0..crate::ingress::RELEASE_GROUP_CAPACITY {
                let Some((identity, slot)) = event.release_target(released_index, self.plan.id())
                else {
                    continue;
                };

                for voice in self.performance_span(slot, identity.index()) {
                    let offset = event.position.quantum_offset();
                    if let Some(target) = self.gate_row(slot, voice) {
                        self.push_timed_control(
                            target.slot,
                            offset,
                            crate::quantities::ParameterValue::ZERO,
                        );
                    }
                    for index in 0..self.plan.note_magnitudes_of(slot).len() {
                        let Some(magnitude) =
                            self.plan.note_magnitudes_of(slot).get(index).copied()
                        else {
                            break;
                        };
                        if magnitude.magnitude == crate::node::NoteMagnitude::Trigger
                            && let Some(row) = self.voice_row(magnitude.parameter.index(), voice)
                        {
                            self.push_timed_write(
                                row,
                                offset,
                                crate::quantities::ParameterValue::ZERO,
                                false,
                            );
                        }
                    }
                }
            }
            // The magnitudes go in **at the note's own offset**, which is what
            // `SOUND-INV-021`'s "a gate raised at the same sample must see them already
            // applied" requires: a kernel applies every control due at a frame before it
            // writes that frame, so a magnitude one sample later would leave the note's first
            // frame carrying the previous note's pitch. That placement is what
            // `a_notes_magnitudes_are_in_force_on_the_sample_its_gate_rises` asserts, and a
            // one-frame displacement fails it.
            //
            // They are written **before** the gate, and that order is currently not
            // observable — measured, not assumed: moving this block after the gate write
            // fails no test. It cannot be, because the two land at one offset and the
            // envelope's gate law does not read the velocity; the multiplier is applied where
            // the sample is emitted, after every control due at that frame. The order is kept
            // because it costs nothing and it is the one that stays correct if a kernel ever
            // does read a magnitude while handling its own edge.
            if let Some((identity, slot, key, velocity, attack)) = Self::played_note(event) {
                for voice in self.performance_span(slot, identity.index()) {
                    for position in 0..self.plan.note_magnitudes_of(slot).len() {
                        let Some(magnitude) =
                            self.plan.note_magnitudes_of(slot).get(position).copied()
                        else {
                            break;
                        };
                        if !attack
                            || !self
                                .plan
                                .parameter_targets()
                                .get(magnitude.parameter.index())
                                .is_some_and(|target| {
                                    target.write_policy
                                        == crate::plan::ParameterWritePolicy::NoteContext
                                })
                        {
                            continue;
                        }
                        let Some(context) =
                            self.plan.sampler_note_context(&magnitude, key, velocity)
                        else {
                            continue;
                        };
                        let matched = matches!(
                            context.kind(),
                            crate::sample::prepared::SamplerContextKind::Selected(_)
                        );
                        let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                            continue;
                        };
                        let Some(node) = self.slot_node(row) else {
                            continue;
                        };
                        self.push_sampler_control(node, event.position.quantum_offset(), context);
                        if matched {
                            self.push_timed_write(
                                row,
                                event.position.quantum_offset(),
                                crate::quantities::ParameterValue::ONE,
                                true,
                            );
                        } else {
                            self.diagnostics.count_note_outside_zone();
                        }
                    }
                    for position in 0..self.plan.note_magnitudes_of(slot).len() {
                        let Some(magnitude) =
                            self.plan.note_magnitudes_of(slot).get(position).copied()
                        else {
                            break;
                        };
                        if matches!(magnitude.magnitude, crate::node::NoteMagnitude::Source(_))
                            || (!attack
                                && magnitude.magnitude == crate::node::NoteMagnitude::Trigger)
                        {
                            continue;
                        }
                        if self
                            .plan
                            .parameter_targets()
                            .get(magnitude.parameter.index())
                            .is_some_and(|target| {
                                target.write_policy
                                    == crate::plan::ParameterWritePolicy::NoteContext
                            })
                        {
                            continue;
                        }
                        let selected = self.plan.magnitude_value(&magnitude, key, velocity);
                        let Some(value) = selected else {
                            // ADR-0026 clause 2: a trigger the note's key or velocity does not
                            // select is written nothing and the note is counted as outside
                            // the zone; a pitch with no tuning cannot reach here, admission
                            // refused it.
                            if magnitude.magnitude == crate::node::NoteMagnitude::Trigger {
                                self.diagnostics.count_note_outside_zone();
                            }
                            continue;
                        };
                        // The row of the note's own voice instance (`P06-S001`).
                        let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                            continue;
                        };
                        // A new occurrence starts with its per-note layer at identity: whatever
                        // bend the voice's previous occupant carried ends with it.
                        let value = if magnitude.magnitude == crate::node::NoteMagnitude::Pitch
                            && let Some(lane) = self
                                .plan
                                .parameter_targets()
                                .get(row)
                                .and_then(|target| target.unison)
                        {
                            crate::quantities::ParameterValue::saturating(
                                value.as_f32() * lane.pitch_ratio.as_f32(),
                            )
                        } else {
                            value
                        };
                        self.push_timed_write(row, event.position.quantum_offset(), value, attack);
                    }
                }
            }
            // ADR-0026 clause 5: the off edge reaches every trigger destination of the
            // note's scope at the release's own position, through the destination's slot as
            // the on edge did.
            if let EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            } = event.payload
                && let Some(slot) = event.note_of()
            {
                for voice in self.performance_span(slot, identity.index()) {
                    for position in 0..self.plan.note_magnitudes_of(slot).len() {
                        let Some(magnitude) =
                            self.plan.note_magnitudes_of(slot).get(position).copied()
                        else {
                            break;
                        };
                        if magnitude.magnitude != crate::node::NoteMagnitude::Trigger {
                            continue;
                        }
                        let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                            continue;
                        };
                        self.push_timed_write(
                            row,
                            event.position.quantum_offset(),
                            crate::quantities::ParameterValue::ZERO,
                            false,
                        );
                    }
                }
            }
            if let EventPayload::Bend { identity, cents } = event.payload
                && let Some(slot) = event.note_of()
            {
                let sum = crate::node::ModulationSum::from_bend(cents);

                for voice in self.performance_span(slot, identity.index()) {
                    for position in 0..self.plan.note_magnitudes_of(slot).len() {
                        let Some(magnitude) =
                            self.plan.note_magnitudes_of(slot).get(position).copied()
                        else {
                            break;
                        };
                        if magnitude.magnitude != crate::node::NoteMagnitude::Pitch {
                            continue;
                        }
                        let Some(row) = self.voice_row(magnitude.parameter.index(), voice) else {
                            continue;
                        };
                        self.push_timed_modulation(row, event.position.quantum_offset(), sum);
                    }
                }
            }
            // ADR-0058's two loop-reserved controls, on the instance the identity's index
            // names. Neither is a parameter write, so neither passes through a slot: a fade
            // and a reset are the loop's own operations on a voice, not values a caller set.
            match event.payload {
                EventPayload::Fade { identity, frames } => {
                    for instance in self.steal_instances(identity, event.note_of()) {
                        let value = crate::quantities::ParameterValue::from_frames(frames);
                        for position in 0..self.plan.sum_groups().len() {
                            let Some(slot) =
                                self.plan.group_instance_node(position, instance, true)
                            else {
                                continue;
                            };
                            self.push_node_control(
                                slot.index(),
                                event.position.quantum_offset(),
                                kernels::ControlIndex::FADE_OUT,
                                value,
                            );
                        }
                    }
                }
                EventPayload::Reset { identity } => {
                    for instance in self.steal_instances(identity, event.note_of()) {
                        for position in 0..self.plan.instance_groups().len() {
                            let Some(slot) =
                                self.plan.group_instance_node(position, instance, false)
                            else {
                                continue;
                            };
                            self.push_node_control(
                                slot.index(),
                                event.position.quantum_offset(),
                                kernels::ControlIndex::RESET,
                                crate::quantities::ParameterValue::ZERO,
                            );
                        }
                    }
                }
                _ => {}
            }
            let (Some(target), Some(value)) = (event.target(), self.timed_value(event.payload))
            else {
                continue;
            };
            for row in target.slot..target.slot.saturating_add(target.rows) {
                self.push_timed_control(row, event.position.quantum_offset(), value);
            }
        }
    }

    /// The row of a parameter group that a note's voice instance owns: the group's first
    /// row plus the identity's index, which is the instance the occurrence sounds on
    /// (`P06-S001`). A group of one row — a played node outside the voice scope — is shared
    /// by every occurrence, as it was before instancing. `None` where the index is outside
    /// a group of several — an identity the plan's partition does not hold — so nothing is
    /// written rather than another voice's row.
    fn voice_row(&self, first: usize, index: u16) -> Option<usize> {
        self.plan
            .parameter_row_for_identity(
                crate::plan::ParameterSlot::new(self.plan.id(), first),
                index,
            )
            .map(crate::plan::ParameterRow::index)
    }

    /// The voice instance a steal's identity names, or `None` where the index lies outside
    /// the plan's partition — the same refusal `voice_row` makes, so a bad index selects no
    /// step rather than one scheduled after the last instance. An independent read found the
    /// index taken unchecked.
    fn steal_instances(
        &self,
        identity: crate::identity::NoteIdentity,
        slot: Option<crate::plan::NoteSlot>,
    ) -> std::ops::Range<usize> {
        let span = slot.map_or(identity.index()..=identity.index(), |slot| {
            self.performance_span(slot, identity.index())
        });
        usize::from(*span.start())
            ..(usize::from(*span.end()) + 1).min(self.plan.voice_instances().get() as usize)
    }

    /// The node of a row that a modulation lands on and whose control is sample-positioned,
    /// or `None` for every other row (`SOUND-INV-027`).
    fn modulated_sample_row_node(&self, row: usize) -> Option<usize> {
        if !self.modulated.get(row).copied().unwrap_or(false) {
            return None;
        }
        let target = self.plan.parameter_targets().get(row)?;
        if !matches!(target.rate, ControlRate::Sample) {
            return None;
        }
        Some(target.node.index())
    }

    /// The voice instance a scheduled record belongs to, or `None` for a record outside
    /// every instance group — a node the plan renders once. One indexed read of the table
    /// preparation built from the plan's instance groups; the pre-pass uses it to hand a
    /// modulator its instance's reset (ADR-0058 clause 4). An independent read found this
    /// as a bounded walk over the groups, which is a search the loop may not perform.
    fn instance_of(&self, node: usize) -> Option<usize> {
        let instance = self.record_instance.get(node).copied()?;
        (instance != u16::MAX).then_some(usize::from(instance))
    }

    /// The node a parameter slot's control belongs to, from the target table.
    fn slot_node(&self, slot: usize) -> Option<usize> {
        self.plan
            .parameter_targets()
            .get(slot)
            .map(|target| target.node.index())
    }

    /// Append one control change to a node's run, composed through its parameter slot.
    ///
    /// The one place a run is written, so the gate, the magnitudes `SOUND-INV-021` adds
    /// beside it and an adopted activation's gate-downs are placed by the same rule — and
    /// the counting sort's two passes stay symmetric, because a second inline copy of this
    /// is how a run comes to be filled past what pass one counted. It is also the one place
    /// a sample-positioned write meets `SOUND-INV-023`'s slot: the value a caller sent is
    /// the override layer, and what the kernel is handed is the slot's resolved value, so a
    /// modulation in force on the destination is composed into a note's pitch as it is
    /// into an automated one. Every step is bounds-checked; a slot the plan has no row for
    /// or a full run writes nothing rather than panicking on the audio thread.
    fn push_timed_control(
        &mut self,
        slot: usize,
        offset: crate::time::QuantumOffset,
        value: crate::quantities::ParameterValue,
    ) {
        self.push_timed_write(slot, offset, value, false);
    }

    /// [`Self::push_timed_control`], and with `fresh` the row's modulation layer returned to
    /// its law's identity first: a note-on's magnitudes start a new occurrence, whose
    /// per-note expression is its own (`SOUND-INV-021`'s bend, ADR-0058 clause 5).
    fn push_timed_write(
        &mut self,
        slot: usize,
        offset: crate::time::QuantumOffset,
        value: crate::quantities::ParameterValue,
        fresh: bool,
    ) {
        let (Some(target), Some(composed)) = (
            self.plan.parameter_targets().get(slot).copied(),
            self.parameter_slots.get_mut(slot),
        ) else {
            return;
        };
        let (node, control) = (target.node.index(), target.control);
        if fresh {
            let _ = composed.express(target.law.identity());
        }
        let value = composed.write_override(value);
        self.push_node_control(node, offset, control, value);
    }

    /// A per-note bend: the row's modulation layer set and the resolved value written at the
    /// offset — `SOUND-INV-023`'s composition, the law applied in the slot and never here.
    fn push_timed_modulation(
        &mut self,
        slot: usize,
        offset: crate::time::QuantumOffset,
        sum: crate::node::ModulationSum,
    ) {
        let (Some(target), Some(composed)) = (
            self.plan.parameter_targets().get(slot).copied(),
            self.parameter_slots.get_mut(slot),
        ) else {
            return;
        };
        let (node, control) = (target.node.index(), target.control);
        let value = composed.express(sum);
        self.push_node_control(node, offset, control, value);
    }

    /// Append one control change to a node's run, by node.
    ///
    /// The tail of [`Self::push_timed_control`], and the whole of a loop-reserved control's
    /// path (ADR-0058's fade and reset): those address a step rather than a parameter, so
    /// there is no slot to compose through and nothing a caller could have set. Every step is
    /// bounds-checked; a node the run table has no entry for or a full run writes nothing.
    fn push_node_control(
        &mut self,
        node: usize,
        offset: crate::time::QuantumOffset,
        control: kernels::ControlIndex,
        value: crate::quantities::ParameterValue,
    ) {
        self.push_node_action(node, TimedControl::parameter(offset, control, value));
    }
    fn push_sampler_control(
        &mut self,
        node: usize,
        offset: QuantumOffset,
        context: crate::sample::prepared::SamplerContext,
    ) {
        self.push_node_action(node, TimedControl::sampler(offset, context));
    }
    fn push_node_action(&mut self, node: usize, action: TimedControl) {
        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.rehearsal_usage.require_control();
        let (Some(base), Some(end), Some(filled)) = (
            self.control_starts.get(node).copied(),
            self.control_starts.get(node.saturating_add(1)).copied(),
            self.control_fill.get(node).copied(),
        ) else {
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage.reject_control();
            return;
        };
        if filled >= end.saturating_sub(base) {
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage.reject_control();
            return;
        }
        let Some(slot) = self
            .timed_controls
            .get_mut(base.saturating_add(filled) as usize)
        else {
            #[cfg(feature = "mixed-transfer-rehearsal")]
            self.rehearsal_usage.reject_control();
            return;
        };
        *slot = action;
        #[cfg(feature = "mixed-transfer-rehearsal")]
        self.rehearsal_usage.wrote_control();
        if let Some(fill) = self.control_fill.get_mut(node) {
            *fill = fill.saturating_add(1);
        }
    }

    /// Resolve every admitted event's target **once**, in the order the call will apply them.
    ///
    /// This is the only place the live-note registry is written, and it runs after the sort
    /// so the walk is in render order. That matters for one case and it is not exotic: a
    /// producer that plays a note, releases it and plays another may have both occurrences
    /// on the same index, and only a walk in application order sees the first end before the
    /// second begins. Resolving inside the per-quantum passes instead would read a registry
    /// those same passes were mutating, and the two passes would stop agreeing — which is
    /// what makes the counts the first produces describe the writes the second performs.
    ///
    /// An orphan release is counted here rather than silently skipped: `SOUND-INV-017`
    /// requires an identity naming no live note to be *refused and counted*, and this is
    /// where the refusal happens.
    fn resolve_nodes(&mut self, pending: &mut PendingCounts) -> Result<(), RenderError> {
        for index in 0..self.scratch_len {
            let Some(event) = self.event_scratch.get(index).copied() else {
                break;
            };
            let mut note_of = None;
            let mut released = [None; crate::ingress::RELEASE_GROUP_CAPACITY];
            let target = match event.payload {
                EventPayload::ReleaseGroup(group) => {
                    for (index, identity) in group.identities().enumerate() {
                        if let Some(note) = self.live_notes.release(identity) {
                            if let Some(entry) = released.get_mut(index) {
                                *entry = Some(
                                    u32::try_from(note.index())
                                        .ok()
                                        .and_then(|index| index.checked_add(1))
                                        .and_then(std::num::NonZeroU32::new)
                                        .ok_or(RenderError::NoteTargetUnrepresentable {
                                            index: note.index(),
                                        })?,
                                );
                            }
                        } else {
                            pending.orphan_note = pending.orphan_note.saturating_add(1);
                            pending.last_orphan_note = Some(identity);
                        }
                    }
                    None
                }
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::On { slot, key, .. },
                } => {
                    // The on edge names what is played; the registry records it against the
                    // occurrence so the release does not have to carry it — and the key, so a
                    // bend can move the pitch from what the key resolved to.
                    self.live_notes.admit(identity, slot, key);
                    self.note_target(slot, identity)
                }
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::Off,
                } => match self.live_notes.release(identity) {
                    // The slot is kept on the event: since ADR-0026 a release also writes
                    // the off edge to the note's trigger destinations, and both passes
                    // read the slot from here rather than from the registry.
                    Some(slot) => {
                        note_of = Some(slot);
                        self.note_target(slot, identity)
                    }
                    None => {
                        pending.orphan_note = pending.orphan_note.saturating_add(1);
                        pending.last_orphan_note = Some(identity);
                        None
                    }
                },
                EventPayload::SetParameter { slot, .. } => self
                    .plan
                    .parameter_targets()
                    .get(slot.index())
                    .filter(|row| matches!(row.rate, ControlRate::Sample))
                    .map(|row| ResolvedTarget {
                        slot: slot.index(),
                        rows: row.instances.get() as usize,
                    }),
                EventPayload::ScopedRestore(restore) => {
                    let group = self.plan.parameter_targets().get(restore.slot().index());
                    if restore.controller().is_none()
                        && group.is_some_and(|row| matches!(row.rate, ControlRate::Sample))
                    {
                        self.scoped_target(restore)
                    } else {
                        None
                    }
                }
                // ADR-0058 clause 5: the taken note is ended as its fade begins. Its own
                // release, should one reach the loop, is then an orphan; the compiled path
                // drops it at preparation and counts it there. The fade and the reset land
                // through the instance groups rather than a target, so neither has one.
                EventPayload::Fade { identity, .. } => {
                    // A fade whose identity names no live note is as much an orphan as a
                    // release that does, and is counted as one: preparation stamps a fade
                    // against a note it holds live, so only a stale or foreign one gets here.
                    note_of = self.live_notes.release(identity);
                    if let Some(mark) = self.prepass_marks.get_mut(usize::from(identity.index())) {
                        mark.faded_note = note_of;
                    }
                    if note_of.is_none() {
                        pending.orphan_note = pending.orphan_note.saturating_add(1);
                        pending.last_orphan_note = Some(identity);
                    }
                    None
                }
                EventPayload::Reset { identity } => {
                    note_of = self
                        .prepass_marks
                        .get_mut(usize::from(identity.index()))
                        .and_then(|mark| mark.faded_note.take());
                    None
                }
                EventPayload::Controller(_) | EventPayload::RestoreController(_) => None,
                // `SOUND-INV-017`: an expression event naming no live note is an orphan,
                // refused and counted. It lands through the magnitudes, so it has no target.
                EventPayload::Bend { identity, .. } | EventPayload::Expression { identity, .. } => {
                    note_of = self.live_notes.note_and_key(identity).map(|(slot, _)| slot);
                    if let (
                        Some(slot),
                        EventPayload::Expression {
                            expression: crate::controller::NoteExpression::Legato { key, .. },
                            ..
                        },
                    ) = (note_of, event.payload)
                    {
                        self.live_notes.admit(identity, slot, key);
                    }
                    if note_of.is_none() {
                        pending.orphan_note = pending.orphan_note.saturating_add(1);
                        pending.last_orphan_note = Some(identity);
                    }
                    None
                }
            };
            if let Some(slot) = self.event_scratch.get_mut(index) {
                slot.resolved = if matches!(event.payload, EventPayload::ReleaseGroup(_)) {
                    crate::render::ResolvedEvent::Group(released)
                } else {
                    crate::render::ResolvedEvent::Ordinary {
                        target,
                        note: note_of,
                    }
                };
            }
        }
        Ok(())
    }

    /// Where a note slot's edge lands: the gate control's row for the note's own voice
    /// instance (`P06-S001`).
    fn note_target(
        &self,
        slot: crate::plan::NoteSlot,
        identity: crate::identity::NoteIdentity,
    ) -> Option<ResolvedTarget> {
        let span = self.performance_span(slot, identity.index());
        let mut target = self.gate_row(slot, *span.start())?;
        target.rows = usize::from(*span.end() - *span.start()) + 1;
        Some(target)
    }

    fn performance_span(
        &self,
        slot: crate::plan::NoteSlot,
        index: u16,
    ) -> std::ops::RangeInclusive<u16> {
        let lane = self
            .plan
            .note_targets()
            .get(slot.index())
            .and_then(|target| self.voice_row(target.parameter.index(), index))
            .and_then(|row| self.plan.parameter_targets().get(row))
            .and_then(|row| {
                row.unison
                    .filter(|lane| u32::from(lane.last) < self.plan.voice_instances().get())
            });
        match lane {
            Some(lane) => lane.first..=lane.last,
            None => index..=index,
        }
    }

    fn gate_row(&self, slot: crate::plan::NoteSlot, voice: u16) -> Option<ResolvedTarget> {
        let row = self.plan.note_targets().get(slot.index())?;
        if row.delivery == crate::plan::NoteGateDelivery::TriggerMagnitude {
            return None;
        }
        let voice_row = self.voice_row(row.parameter.index(), voice)?;
        Some(ResolvedTarget {
            slot: voice_row,
            rows: 1,
        })
    }

    /// What it moves it to.
    fn timed_value(&self, payload: EventPayload) -> Option<crate::quantities::ParameterValue> {
        match payload {
            EventPayload::Note { edge, .. } => Some(edge.value()),
            EventPayload::SetParameter { value, .. } => Some(value),
            EventPayload::ScopedRestore(restore) => {
                restore.controller().is_none().then_some(restore.value())
            }
            EventPayload::ReleaseGroup(_)
            | EventPayload::RestoreController(_)
            | EventPayload::Controller(_)
            | EventPayload::Expression { .. }
            | EventPayload::Fade { .. }
            | EventPayload::Reset { .. }
            | EventPayload::Bend { .. } => None,
        }
    }

    /// Render exactly one quantum and append it to the output carry.
    /// Advance one quantum-rate row's segment into its buffer, `SOUND-INV-024`'s one add per
    /// frame. A sample-positioned row has no buffer and advances nothing.
    fn advance_row(&mut self, row: usize) {
        let Some(target) = self.plan.parameter_targets().get(row) else {
            return;
        };
        let quantum = target.processing_rate.quantum();
        let Some(offset) = self.ramp_offsets.get(row).copied() else {
            return;
        };
        let (Some(slot), Some(buffer)) = (
            self.parameter_slots.get_mut(row),
            self.ramp_buffers
                .get_mut(offset..offset.saturating_add(quantum)),
        ) else {
            return;
        };
        slot.advance(buffer);
    }

    /// Compose one modulation edge into its row (`SOUND-INV-027`): the source's first frame
    /// this quantum times the edge's depth, gathered into the row's pending sum; and, on the
    /// row's last edge, the sum composed under the row's law and the segment advanced. The
    /// law runs in the slot; nothing here composes.
    fn compose_modulation(&mut self, step: crate::plan::ModulationStep) {
        let value = match step.source_ref() {
            crate::plan::ModulationSourceRef::Buffer(buffer) => {
                let Some(region) = self.plan.region(buffer) else {
                    return;
                };
                self.buffers.get(region.offset()).copied().unwrap_or(0.0)
            }
            crate::plan::ModulationSourceRef::Delayed(slot) => self
                .delayed_modulations
                .get(slot.index())
                .copied()
                .unwrap_or(0.0),
            crate::plan::ModulationSourceRef::Parameter { row, read } => match read {
                crate::script::ParameterRead::Base => self
                    .parameter_slots
                    .get(row.index())
                    .map_or(0.0, |slot| slot.base().as_f32()),
                crate::script::ParameterRead::Automated => self
                    .parameter_slots
                    .get(row.index())
                    .map_or(0.0, |slot| slot.automated().as_f32()),
                crate::script::ParameterRead::PreviousResolved => self
                    .script_values
                    .get(row.index())
                    .map_or(0.0, |values| values.previous.as_f32()),
            },
        };
        let Some(slot) = self.parameter_slots.get_mut(step.row()) else {
            return;
        };
        slot.accumulate(step.depth() * value);
        if step.last() {
            let _ = slot.compose_pending();
            self.advance_row(step.row());
        }
    }

    /// The modulation pre-pass (`SOUND-INV-027`): every row a modulation does not land on
    /// advances its segment; the quantum's steal resets are marked per instance; and the
    /// plan's leading operations — the modulation sources' steps and every composition —
    /// run, each modulated row advancing once its last edge has been composed. `cursor` is
    /// where this quantum's events begin in the scratch, which the collection that follows
    /// walks from the same place.
    fn render_prepass(&mut self, cursor: usize, timeline: crate::time::QuantumTimeline<'_>) {
        for (values, slot) in self.script_values.iter_mut().zip(&self.parameter_slots) {
            values.automated = slot.automated();
        }
        for row in 0..self.parameter_slots.len() {
            if self.modulated.get(row).copied().unwrap_or(false) {
                continue;
            }
            if let Some(slot) = self.parameter_slots.get_mut(row) {
                slot.clear_seed_prepass();
            }
            if self.ramp_offsets.get(row).copied().unwrap_or(usize::MAX) != usize::MAX {
                self.advance_row(row);
            }
        }

        // ADR-0058 clause 4 reaches a modulator here: its instance is reset at the frame the
        // steal names, before that frame is written, exactly as the main walk's kernels are
        // reset through their runs. Two resets of one instance inside one quantum keep the
        // later, which is the one the new note starts after.
        for marks in &mut self.prepass_marks {
            marks.reset = false;
            marks.assignments = Default::default();
        }
        if let Ok(end) = self.clock.checked_add(FrameCount::QUANTUM) {
            let mut index = cursor;
            while let Some(event) = self.event_scratch.get(index) {
                if index >= self.scratch_len || event.position >= end {
                    break;
                }
                index += 1;
                if let EventPayload::Note {
                    identity,
                    edge: NoteEdge::On { slot, .. },
                } = event.payload
                    && let Some(target) = self.plan.note_targets().get(slot.index())
                {
                    for voice in self.performance_span(slot, identity.index()) {
                        if let Some(row) = self.voice_row(target.parameter.index(), voice)
                            && let Some(instance) =
                                self.slot_node(row).and_then(|node| self.instance_of(node))
                            && let Some(mark) = self.prepass_marks.get_mut(instance)
                        {
                            mark.assignments.mark_assignment(
                                if self.plan.has_voice_group_policy() {
                                    target.scope_instrument
                                } else {
                                    None
                                },
                                event.position.quantum_offset(),
                            );
                        }
                    }
                }
                if let EventPayload::Reset { identity } = event.payload {
                    for instance in self.steal_instances(identity, event.note_of()) {
                        let offset = event.position.quantum_offset();
                        if let Some(mark) = self.prepass_resets.get_mut(instance) {
                            *mark = TimedControl::parameter(
                                offset,
                                kernels::ControlIndex::RESET,
                                crate::quantities::ParameterValue::ZERO,
                            );
                        }
                        if let Some(due) = self.prepass_marks.get_mut(instance) {
                            due.reset = true;
                        }
                        let voice_tag = crate::plan::VoiceInstanceIndex::measured(instance);
                        for (slot_idx, owner) in
                            self.plan.delayed_modulation_voices().iter().enumerate()
                        {
                            if *owner == Some(voice_tag)
                                && let Some(cell) = self.delayed_modulations.get_mut(slot_idx)
                            {
                                *cell = 0.0;
                            }
                        }
                    }
                }
            }
        }

        self.walk_ops(0, self.plan.prepass_ops(), timeline, true);
    }

    /// Generate base-rate per-sample pitch articulation buffers for active voices in this quantum.
    ///
    /// Takes an O(1) early return when no voice has active per-note glide/vibrato and no
    /// articulated note-on/legato arrives in the quantum, preserving zero overhead and
    /// bit-identical execution for unarticulated plans.
    fn prepare_quantum_articulation(&mut self, cursor: usize) {
        self.voice_art_event_len = 0;
        let Ok(end) = self.clock.checked_add(FrameCount::QUANTUM) else {
            return;
        };
        let mut index = cursor;
        while let Some(event) = self.event_scratch.get(index) {
            if index >= self.scratch_len || event.position >= end {
                break;
            }
            index += 1;
            let record = match event.payload {
                EventPayload::Note {
                    identity,
                    edge:
                        NoteEdge::On {
                            slot, articulation, ..
                        },
                } => {
                    if !self.any_voice_articulation_active
                        && self.voice_art_event_len == 0
                        && articulation.is_none()
                    {
                        None
                    } else {
                        let span = self.performance_span(slot, identity.index());
                        Some(crate::render::TimedArticulation {
                            first_voice: *span.start(),
                            last_voice: *span.end(),
                            offset: event.position.quantum_offset(),
                            articulation: Some(articulation),
                        })
                    }
                }
                EventPayload::Expression {
                    identity,
                    expression: crate::controller::NoteExpression::Legato { articulation, .. },
                } => {
                    if (!self.any_voice_articulation_active
                        && self.voice_art_event_len == 0
                        && articulation.is_none())
                        || event.note_of().is_none()
                    {
                        None
                    } else if let Some(slot) = event.note_of() {
                        let span = self.performance_span(slot, identity.index());
                        Some(crate::render::TimedArticulation {
                            first_voice: *span.start(),
                            last_voice: *span.end(),
                            offset: event.position.quantum_offset(),
                            articulation: Some(articulation),
                        })
                    } else {
                        None
                    }
                }
                EventPayload::Reset { identity } => {
                    if !self.any_voice_articulation_active && self.voice_art_event_len == 0 {
                        None
                    } else {
                        let range = self.steal_instances(identity, event.note_of());
                        if range.start < range.end {
                            let first = u16::try_from(range.start).unwrap_or(u16::MAX);
                            let last =
                                u16::try_from(range.end.saturating_sub(1)).unwrap_or(u16::MAX);
                            Some(crate::render::TimedArticulation {
                                first_voice: first,
                                last_voice: last,
                                offset: event.position.quantum_offset(),
                                articulation: None,
                            })
                        } else {
                            None
                        }
                    }
                }
                _ => None,
            };
            if let Some(entry) = record
                && let Some(slot) = self.voice_art_events.get_mut(self.voice_art_event_len)
            {
                *slot = entry;
                self.voice_art_event_len += 1;
            }
        }

        if !self.any_voice_articulation_active && self.voice_art_event_len == 0 {
            return;
        }

        let quantum = QUANTUM_FRAMES as usize;
        let rate_hz = f64::from(self.plan.sample_rate().as_f32());
        let event_len = self.voice_art_event_len;
        self.any_voice_articulation_active = false;

        for voice in 0..self.voice_articulations.len() {
            let voice_u16 = u16::try_from(voice).unwrap_or(u16::MAX);
            let mut has_event = false;
            for ev_idx in 0..event_len {
                if let Some(ev) = self.voice_art_events.get(ev_idx)
                    && voice_u16 >= ev.first_voice
                    && voice_u16 <= ev.last_voice
                {
                    has_event = true;
                    break;
                }
            }
            let Some(lane) = self.voice_articulations.get_mut(voice) else {
                continue;
            };
            if !lane.state.is_active() && !has_event {
                lane.active_in_quantum = false;
                continue;
            }
            let buf_start = voice.saturating_mul(quantum);
            let mut touched_active = false;
            for frame in 0..quantum {
                if has_event {
                    for ev_idx in 0..event_len {
                        if let Some(ev) = self.voice_art_events.get(ev_idx)
                            && ev.offset.as_usize() == frame
                            && voice_u16 >= ev.first_voice
                            && voice_u16 <= ev.last_voice
                        {
                            match ev.articulation {
                                Some(art) => lane.state.activate(art),
                                None => lane.state.clear(),
                            }
                        }
                    }
                }
                let sample = if lane.state.is_active() {
                    touched_active = true;
                    lane.state.next_sample(rate_hz)
                } else {
                    crate::articulation::VoicePitchSample::IDENTITY
                };
                if let Some(out) = self.voice_pitch_buffers.get_mut(buf_start + frame) {
                    *out = sample;
                }
            }
            lane.active_in_quantum = touched_active;
            if touched_active || lane.state.is_active() {
                self.any_voice_articulation_active = true;
            }
        }
    }

    /// Run `ops[first..end]`, in order. In the pre-pass a node step is handed its
    /// instance's reset mark as its positioned controls; in the main walk it is handed its
    /// run of the quantum's collected changes.
    fn walk_ops(
        &mut self,
        first: usize,
        end: usize,
        timeline: crate::time::QuantumTimeline<'_>,
        prepass: bool,
    ) {
        let quantum = QUANTUM_FRAMES as usize;
        for index in first..end {
            // Borrowed, not copied. A step is the widest thing the schedule holds and a
            // prepared record is the widest variant of its enum; copying either per node
            // per quantum would be work proportional to the representation rather than to
            // the audio. The three fields below are disjoint, which is what lets one loop
            // hold a shared borrow of the plan while it writes state and buffers.
            let Some(op) = self.plan.ops().get(index) else {
                break;
            };
            match op {
                // The whole schedule walk, for every node kind there will ever be. What
                // runs is a function pointer the compiler resolved; this loop does not
                // know what kind of node it just ran, which is ADR-0004 clause 2 — adding
                // a node adds a kernel and a registry entry, and adds nothing here.
                PlanOp::Node(step) => {
                    let Some(prepared) = self.plan.prepared_nodes().get(step.prepared().index())
                    else {
                        continue;
                    };
                    let node = step.node().index();
                    let instance = self.instance_of(node);
                    let gates: &mut [TimedControl] = if prepass {
                        // A modulator's one positioned control is its instance's reset.
                        match instance {
                            Some(instance) => {
                                let due = usize::from(
                                    self.prepass_marks
                                        .get(instance)
                                        .is_some_and(|mark| mark.reset),
                                );
                                self.prepass_resets
                                    .get_mut(instance..instance.saturating_add(due))
                                    .unwrap_or(&mut [])
                            }
                            None => &mut [],
                        }
                    } else {
                        // Resolved before the arena is borrowed mutably: these are two
                        // disjoint fields of one renderer, and taking the slice first is
                        // what lets the borrow checker see that.
                        let (Some(start), Some(end), Some(filled)) = (
                            self.control_starts.get(node).copied(),
                            self.control_starts.get(node + 1).copied(),
                            self.control_fill.get(node).copied(),
                        ) else {
                            continue;
                        };
                        // The count pass reserves an upper bound: a sampler range miss,
                        // for example, omits its trigger. Unwritten capacity can contain
                        // controls from an earlier quantum and must never reach a kernel.
                        let written_end = start.saturating_add(filled).min(end);
                        self.timed_controls
                            .get_mut(start as usize..written_end as usize)
                            .unwrap_or(&mut [])
                    };
                    for control in &mut *gates {
                        control.processing_rate = step.processing_rate;
                    }
                    let Some(state) = self.node_states.get_mut(node) else {
                        continue;
                    };
                    let (Some(ramp_start), Some(ramp_end)) = (
                        self.ramp_starts.get(node).copied(),
                        self.ramp_starts.get(node + 1).copied(),
                    ) else {
                        continue;
                    };
                    let ramps = self.ramp_buffers.get(ramp_start..ramp_end).unwrap_or(&[]);
                    let Some(history) = self.history.get_mut(node) else {
                        continue;
                    };
                    let pitch_art = if prepass {
                        &[][..]
                    } else if let Some(voice) = instance
                        && self
                            .voice_articulations
                            .get(voice)
                            .is_some_and(|lane| lane.active_in_quantum)
                    {
                        let start = voice.saturating_mul(quantum);
                        self.voice_pitch_buffers
                            .get(start..start.saturating_add(quantum))
                            .unwrap_or(&[])
                    } else {
                        &[][..]
                    };
                    let Some(mut io) = kernels::bind(
                        &mut self.buffers,
                        self.plan.regions(),
                        step,
                        timeline
                            .with_delay_clock(self.plan.delay_clock.as_deref())
                            .with_pitch_articulation(pitch_art),
                        gates,
                        ramps,
                        kernels::NodeResources {
                            host_input: self
                                .input_carry
                                .get(self.input_offset..self.input_offset + QUANTUM_FRAMES as usize)
                                .unwrap_or(&[]),
                            history: history.as_mut(),
                            samples: self.plan.prepared_samples(),
                            sampler_maps: self.plan.sampler_map_resources(),
                            scripts: crate::script::ScriptResources {
                                programs: self.plan.prepared_scripts(),
                                parameters: &self.script_values,
                            },
                        },
                    ) else {
                        continue;
                    };
                    io.assignments = instance
                        .and_then(|i| self.prepass_marks.get(i))
                        .map_or(crate::time::VoiceAssignments::default(), |mark| {
                            mark.assignments
                        });
                    step.kernel().run(prepared, state, &mut io);
                }
                PlanOp::FeedbackWrite { node, source } => {
                    let (Some(history), Some(region)) = (
                        self.history.get_mut(node.index()),
                        self.plan.regions().get(source.index()),
                    ) else {
                        continue;
                    };
                    let Some(input) = self
                        .buffers
                        .get(region.offset()..region.offset().saturating_add(history.len()))
                    else {
                        continue;
                    };
                    history.copy_from_slice(input);
                }
                PlanOp::CaptureModulation { slot, source } => {
                    let (Some(target), Some(region)) = (
                        self.delayed_modulations.get_mut(slot.index()),
                        self.plan.region(*source),
                    ) else {
                        continue;
                    };
                    let last = region
                        .offset()
                        .saturating_add(region.length().saturating_sub(1));
                    let raw = self.buffers.get(last).copied().unwrap_or(0.0);
                    *target = if raw.is_finite() { raw } else { 0.0 };
                }
                PlanOp::Modulate(step) => {
                    let step = *step;
                    self.compose_modulation(step);
                }
                PlanOp::Output { source } => {
                    // ADR-0041 clause 11: the plan's output signal already has the
                    // stream's layout and its arrangement, so the boundary is **one
                    // contiguous copy** rather than a channel-strided write per channel.
                    // The transpose the planar renderer performed here is what the
                    // conversion removes, and EVD-0010 measured that loop's index
                    // arithmetic at 45.8 ns per quantum over a frame-strided form.
                    let Some(region) = self.plan.region(*source) else {
                        continue;
                    };
                    let start = self.carry_frames * self.channels;
                    let samples = quantum * self.channels;
                    let (Some(from), Some(into)) = (
                        self.buffers.get(region.offset()..region.offset() + samples),
                        self.output_carry.get_mut(start..start + samples),
                    ) else {
                        continue;
                    };
                    into.copy_from_slice(from);
                }
            }
        }
    }

    fn render_quantum(
        &mut self,
        timeline: crate::time::QuantumTimeline<'_>,
    ) -> Result<(), RenderError> {
        let quantum = QUANTUM_FRAMES as usize;

        // The main walk: everything after the pre-pass, whose rows were advanced and whose
        // sources were run by `render_prepass` before this quantum's controls were placed.
        self.walk_ops(
            self.plan.prepass_ops(),
            self.plan.ops().len(),
            timeline,
            false,
        );

        // A plan with no output operation renders silence rather than leaving the
        // carry holding whatever the previous quantum left there.
        if !self.has_output {
            let start = self.carry_frames * self.channels;
            let end = start + quantum * self.channels;
            if let Some(region) = self.output_carry.get_mut(start..end) {
                region.fill(0.0);
            }
        }

        for (values, slot) in self.script_values.iter_mut().zip(&self.parameter_slots) {
            values.previous = slot.resolved();
        }
        self.carry_frames += quantum;
        self.clock = self
            .clock
            .checked_advance_quantum()
            .map_err(RenderError::ClockExhausted)?;
        Ok(())
    }

    /// The plan position of an engine time, or `None` where the anchor does not reach
    /// it.
    fn plan_position_of(&self, time: SampleTime) -> Option<PlanPosition> {
        let Ok(delta) = time.difference(self.anchor.time()) else {
            return None;
        };
        if delta.is_negative() {
            return None;
        }
        self.anchor
            .position()
            .checked_add(FrameCount::new(delta.as_i64() as u64))
            .ok()
    }
}

/// Where one render call's quanta take their plan positions.
#[derive(Clone, Copy)]
enum TimelineSource<'a> {
    /// Linear from the anchor.
    Anchor,
    /// The exclusive loop owner's map for exactly one new quantum.
    Mapped(&'a [PlanPosition; QUANTUM_FRAMES as usize]),
    /// A stopped transport's position, for every quantum the call renders.
    Held(Option<PlanPosition>),
}

impl Renderer for PreparedRenderer {
    fn render(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
    ) -> Result<(), RenderError> {
        self.render_observed(output, events, None)
    }
}

impl PreparedRenderer {
    /// Render silent engine quanta without advancing DSP state or consuming events.
    ///
    /// Already rendered carry remains audible at its original time. This primitive
    /// does not pause or re-anchor a musical schedule: the session must replace the
    /// dormant schedule through an activation before it resumes musical playback.
    /// Clock, layout, callback bounds and terminal faults use the normal render path.
    pub fn render_idle(&mut self, mut output: AudioBlockMut<'_>) -> Result<(), RenderError> {
        let quanta = self.validate_output(&mut output)?;
        self.append_input(&output);
        self.consume_input(quanta * QUANTUM_FRAMES as usize);
        for _ in 0..quanta {
            let next = match self.clock.checked_advance_quantum() {
                Ok(next) => next,
                Err(error) => {
                    self.diagnostics.count_clock_exhaustion();
                    self.fault(&mut output);
                    return Err(RenderError::ClockExhausted(error));
                }
            };
            let start = self.carry_frames * self.channels;
            let end = start + QUANTUM_FRAMES as usize * self.channels;
            if let Some(samples) = self.output_carry.get_mut(start..end) {
                samples.fill(0.0);
            }
            self.carry_frames += QUANTUM_FRAMES as usize;
            self.clock = next;
        }
        self.deliver_carry(output);
        Ok(())
    }

    pub(crate) fn validate_output(
        &mut self,
        output: &mut AudioBlockMut<'_>,
    ) -> Result<usize, RenderError> {
        if self.diagnostics.needs_reprepare() {
            output.samples.fill(0.0);
            return Err(RenderError::NeedsReprepare);
        }
        if output.layout() != self.plan.channel_layout() {
            let needed = output.frames().saturating_mul(self.channels);
            return Err(RenderError::OutputBufferShape {
                samples: output.samples.len(),
                frames: output.frames(),
                layout: self.plan.channel_layout(),
                needed,
            });
        }
        let frames = output.frames();
        let maximum = self.plan.maximum_block_size();
        if frames as u64 > maximum.as_u64() {
            // ADR-0021 part 3: a terminal stream-contract fault. The engine makes no
            // claim that the old input epoch continues.
            self.diagnostics.count_oversized_callback();
            self.fault(output);
            return Err(RenderError::OversizedCallback {
                frames: FrameCount::new(frames as u64),
                maximum,
            });
        }
        // ADR-0001 keeps exactly Q frames between the two carries: input waits
        // while already-rendered output drains. This proves all append and
        // consume ranges before accepting events or changing either carry.
        if self.input_frames.checked_add(self.carry_frames) != Some(QUANTUM_FRAMES as usize)
            || self.input_frames.saturating_add(frames) > self.input_carry.len()
        {
            self.fault(output);
            return Err(RenderError::InputCarryInvariant);
        }
        Ok(self.quanta_needed_for(frames))
    }

    fn append_input(&mut self, output: &AudioBlockMut<'_>) {
        let end = self.input_frames + output.frames();
        let tail = &mut self.input_carry[self.input_frames..end];
        if let Some(input) = output.input {
            for (value, frame) in tail.iter_mut().zip(input.chunks_exact(self.channels)) {
                *value = match frame {
                    [left, right] => left * 0.5 + right * 0.5,
                    [mono] => *mono,
                    _ => 0.0,
                };
            }
        } else {
            tail.fill(0.0);
        }
        self.input_frames = end;
    }

    fn consume_input(&mut self, frames: usize) {
        self.input_carry.copy_within(frames..self.input_frames, 0);
        self.input_frames -= frames;
        self.input_offset = 0;
    }

    fn deliver_carry(&mut self, output: AudioBlockMut<'_>) {
        let frames = output.frames();
        let samples = frames * self.channels;
        if let Some(source) = self.output_carry.get(..samples) {
            output.samples.copy_from_slice(source);
        }
        let live = self.carry_frames * self.channels;
        self.output_carry.copy_within(samples..live, 0);
        self.carry_frames -= frames;
    }

    /// Render one caller block, pushing each rendered quantum of every subscribed tap into
    /// the observers' rings (`HOST-INV-023`).
    ///
    /// The store is a parameter for the reason the ingress store is: the host owns it, and
    /// the renderer neither allocates nor keeps it. With `None` this is [`Renderer::render`]
    /// exactly, and with a store the audio is the same — the push is a copy out of the arena
    /// after the schedule walk, which `tests/observation.rs` holds bit for bit.
    pub fn render_observed(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), RenderError> {
        self.render_with_timeline(output, events, observers, TimelineSource::Anchor)
    }

    /// Only the exclusive loop owner supplies a map and its matching sealed events.
    /// This is not a public renderer-only reanchor operation.
    pub(crate) fn render_loop_quantum(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
        positions: &[PlanPosition; QUANTUM_FRAMES as usize],
    ) -> Result<(), RenderError> {
        self.render_loop_quantum_observed(output, events, positions, None)
    }

    pub(crate) fn render_loop_quantum_observed(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
        positions: &[PlanPosition; QUANTUM_FRAMES as usize],
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), RenderError> {
        self.render_with_timeline(output, events, observers, TimelineSource::Mapped(positions))
    }

    /// Render with every new quantum held at `position`: the stopped mixed owner's
    /// timeline, which stands still while live notes and tails keep rendering. The
    /// anchor is untouched, so engine time keeps advancing under the held playhead.
    pub(crate) fn render_held_observed(
        &mut self,
        output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
        position: Option<PlanPosition>,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), RenderError> {
        self.render_with_timeline(output, events, observers, TimelineSource::Held(position))
    }

    /// The plan position the anchor maps the next unrendered sample to, which a
    /// Stop applied at this boundary holds.
    pub(crate) fn plan_position_at_clock(&self) -> Option<PlanPosition> {
        self.plan_position_of(self.clock)
    }

    fn render_with_timeline(
        &mut self,
        mut output: AudioBlockMut<'_>,
        events: TimedEvents<'_>,
        mut observers: Option<&mut crate::observe::ObservationSubscriptions>,
        source: TimelineSource<'_>,
    ) -> Result<(), RenderError> {
        let quanta = self.validate_output(&mut output)?;
        if matches!(source, TimelineSource::Mapped(_)) && (quanta != 1 || self.carry_frames != 0) {
            return Err(RenderError::MappedTimelineSpan {
                quanta,
                carry: FrameCount::new(self.carry_frames as u64),
            });
        }
        let pending = self.resolve_events(events, quanta)?;

        // Committed only now that the call cannot be rejected.
        for _ in 0..pending.stale_epoch {
            self.diagnostics.count_stale_epoch_event();
        }
        for _ in 0..pending.foreign_slot {
            self.diagnostics.count_foreign_slot_event();
        }
        // The identity is the most recent orphan's; ADR-0047 clause 4 wants one named, and
        // the count is what says how many there were.
        if let Some(identity) = pending.last_orphan_note {
            for _ in 0..pending.orphan_note {
                self.diagnostics.count_orphan_note_event(identity);
            }
        }
        for _ in 0..pending.arrival_stamped {
            self.diagnostics.count_arrival_stamped_event();
        }
        for _ in 0..pending.late {
            self.diagnostics.count_late_event();
        }

        let mut cursor = 0;
        let mut timed = 0;
        self.append_input(&output);
        for index in 0..quanta {
            self.input_offset = index * QUANTUM_FRAMES as usize;
            let boundary = self.clock;
            let timeline = match source {
                TimelineSource::Anchor => {
                    crate::time::QuantumTimeline::linear(self.plan_position_of(boundary))
                }
                TimelineSource::Mapped(positions) => {
                    crate::time::QuantumTimeline::mapped(positions)
                }
                TimelineSource::Held(position) => crate::time::QuantumTimeline::held(position),
            };
            cursor = self.apply_control_events(boundary, cursor);
            // `SOUND-INV-027`: the modulation sources and every composition run **before**
            // the quantum's positioned writes are placed, so a write inside the quantum is
            // composed with this quantum's modulation rather than the last one's.
            self.render_prepass(timed, timeline);
            // After the boundary controls and before the quantum: the edges are a property
            // of the samples about to be written, and the kernel that writes them is what
            // places each one.
            if let Err(error) = self.generate_internal_records() {
                self.fault(&mut output);
                return Err(error);
            }
            self.prepare_quantum_articulation(timed);
            self.collect_timed_controls(&mut timed);
            if let Err(error) = self.merge_internal_controls() {
                self.fault(&mut output);
                return Err(error);
            }
            if let Err(error) = self.render_quantum(timeline) {
                if matches!(error, RenderError::ClockExhausted(_)) {
                    self.diagnostics.count_clock_exhaustion();
                    self.fault(&mut output);
                }
                return Err(error);
            }
            // `SOUND-INV-022`'s taps, read by `HOST-INV-023`'s subscribers: after the walk,
            // the tapped regions hold this quantum, and ADR-0005 clause 6 kept them so.
            if let Some(observers) = observers.as_deref_mut() {
                observers.push_quantum(
                    self.plan.id(),
                    self.plan.taps(),
                    self.plan.regions(),
                    &self.buffers,
                );
            }
        }

        // Whatever is left sits inside the last quantum this call rendered, so its
        // control-rate response belongs to the *next* quantum — which the next call
        // renders. Applying it now is applying it at that boundary, because nothing
        // renders in between, and the scratch is cleared on the next call: an earlier
        // revision left these events unapplied, which lost every control change that fell
        // inside a call's final quantum and made automation a function of how the host
        // partitioned its callbacks. That is precisely what ADR-0001 exists to prevent.
        self.apply_control_events(SampleTime::new(u64::MAX), cursor);
        self.consume_input(quanta * QUANTUM_FRAMES as usize);

        self.deliver_carry(output);
        Ok(())
    }
}

#[cfg(feature = "simulated-ingress")]
impl PreparedRenderer {
    /// Only compiled-session readmission can inspect this registry as a whole.
    pub(crate) fn has_replacement_obligations(&self) -> bool {
        self.live_notes.has_live()
    }

    /// The stopped session may retire its compiled registry, never a mixed/live one.
    pub(crate) fn has_readmission_obligations(&self) -> bool {
        if self.mixed_partition.is_some() {
            return true;
        }
        match self.plan.compiled_note_producer() {
            Some(producer) => self.live_notes.has_live_outside(producer),
            None => self.live_notes.has_live(),
        }
    }

    pub(crate) fn readmission_retired_notes(&self) -> crate::quantities::HeldNoteCount {
        self.live_notes.live_count()
    }

    /// Both streams meet at a drained output boundary. Pending live input belongs to
    /// that engine time and must reach both kernels throughout a replacement fade.
    pub(crate) fn inherit_input(&mut self, old: &Self) {
        let count = old.input_frames;
        if let (Some(from), Some(into)) = (
            old.input_carry.get(..count),
            self.input_carry.get_mut(..count),
        ) {
            into.copy_from_slice(from);
            self.input_frames = count;
        } else {
            self.diagnostics.set_needs_reprepare();
        }
    }

    /// Global LFOs keep their clock through a replacement. Both renderers then advance
    /// their own copy. `pairs` was checked against both plans when the replacement was
    /// prepared.
    pub(crate) fn inherit_lfos(
        &mut self,
        old: &Self,
        pairs: &[(crate::plan::NodeSlot, crate::plan::NodeSlot)],
    ) {
        for (from, into) in pairs {
            if let (
                Some(crate::render::NodeState::Lfo(playing)),
                Some(crate::render::NodeState::Lfo(fresh)),
            ) = (
                old.node_states.get(from.index()),
                self.node_states.get_mut(into.index()),
            ) {
                *fresh = *playing;
            }
        }
    }

    /// Seed a fresh renderer after the outgoing carry reached zero. This removes
    /// only the new pair's priming silence, never already rendered old samples.
    pub(crate) fn install_stopped_clock(&mut self, anchor: crate::time::StreamAnchor) {
        self.clock = anchor.time();
        self.anchor = anchor;
        self.carry_frames = 0;
        // A freshly installed epoch has no captured input preceding its boundary.
        // Replacements copy the outgoing pending quantum at the actual handoff.
        self.input_frames = QUANTUM_FRAMES as usize;
        if let Some(prime) = self.input_carry.get_mut(..self.input_frames) {
            prime.fill(0.0);
        } else {
            self.diagnostics.set_needs_reprepare();
        }
    }
}

impl crate::render::DueEvent {
    fn target(&self) -> Option<ResolvedTarget> {
        match self.resolved {
            crate::render::ResolvedEvent::Ordinary { target, .. } => target,
            crate::render::ResolvedEvent::Group(_) => None,
        }
    }
    fn note_of(&self) -> Option<crate::plan::NoteSlot> {
        match self.resolved {
            crate::render::ResolvedEvent::Ordinary { note, .. } => note,
            crate::render::ResolvedEvent::Group(_) => None,
        }
    }
    fn release_target(
        &self,
        index: usize,
        plan: crate::plan::PlanId,
    ) -> Option<(crate::identity::NoteIdentity, crate::plan::NoteSlot)> {
        let EventPayload::ReleaseGroup(group) = &self.payload else {
            return None;
        };
        let crate::render::ResolvedEvent::Group(released) = &self.resolved else {
            return None;
        };
        let slot = usize::try_from(released.get(index)?.as_ref()?.get() - 1).ok()?;
        Some((
            group.identity(index)?,
            crate::plan::NoteSlot::new(plan, slot),
        ))
    }
}

#[cfg(all(test, feature = "mixed-transfer-rehearsal"))]
mod rehearsal_tests;
