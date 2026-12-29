//! Complete cold activation algorithms frozen from 6eabd5a8.
//! Adapters only rename methods/calls and import their original private context.
use super::super::super::*;
use crate::stream::crossing::hot::{gate_at, reaches};
use crate::{
    plan::{NodeSlot, ParameterInstanceSpan},
    quantities::ParameterValue,
    render::{EventPayload, NoteEdge, ScopedParameterRestore, TimedEvent},
    time::SampleTime,
};
fn gate_rows_parent(plan: &CompiledPlan) -> Vec<Vec<usize>> {
    let targets = plan.parameter_targets();
    plan.note_targets()
        .iter()
        .enumerate()
        .map(|(index, note)| {
            let slot = crate::plan::NoteSlot::new(plan.id(), index);
            // Closing a note must also lower every declared trigger destination.
            let triggers: Vec<(NodeSlot, crate::node::kernels::ControlIndex)> = plan
                .note_magnitudes_of(slot)
                .iter()
                .filter(|magnitude| magnitude.magnitude == crate::node::NoteMagnitude::Trigger)
                .map(|magnitude| (magnitude.node, magnitude.control))
                .collect();
            targets
                .iter()
                .enumerate()
                .filter(|(_, target)| {
                    (target.node == note.node && target.control == note.control)
                        || triggers.contains(&(target.node, target.control))
                })
                .map(|(index, _)| index)
                .collect()
        })
        .collect()
}

fn expand_parent(
    plan: &CompiledPlan,
    events: Vec<TimedEvent>,
) -> Result<Vec<TimedEvent>, ActivationBuildError> {
    let count = usize::try_from(plan.voice_instances().get())
        .map_err(|_| ActivationBuildError::CrossingGateLayout)?;
    let mut held = vec![None; count];
    let mut output = Vec::with_capacity(events.len());
    for event in events {
        match event.payload() {
            EventPayload::Note {
                identity,
                edge: NoteEdge::On { slot, .. },
            } => {
                *held
                    .get_mut(usize::from(identity.index()))
                    .ok_or(ActivationBuildError::CrossingGateLayout)? =
                    Some((identity, slot, None));
            }
            EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            } => {
                if let Some(entry) = held.get_mut(usize::from(identity.index()))
                    && entry.is_some_and(|(current, _, _)| current == identity)
                {
                    *entry = None;
                }
            }
            EventPayload::Fade { identity, frames } => {
                if let Some(Some((current, _, until))) = held.get_mut(usize::from(identity.index()))
                    && *current == identity
                {
                    *until = Some(
                        event
                            .envelope()
                            .time()
                            .checked_add(frames)
                            .map_err(|_| ActivationBuildError::CrossingGateLayout)?,
                    );
                }
            }
            EventPayload::ScopedRestore(restore) if restore.crossing_note().is_some() => {
                let Some(note) = restore.crossing_note() else {
                    continue;
                };
                for position in 0..=plan.note_magnitudes_of(note).len() {
                    let Some(group) = gate_at(plan, note, position) else {
                        continue;
                    };
                    let target = plan
                        .parameter_targets()
                        .get(group.index())
                        .ok_or(ActivationBuildError::CrossingGateLayout)?;
                    if target.instances.get() == 1 && target.voice_group.is_none() {
                        output.push(TimedEvent::new(
                            event.envelope(),
                            EventPayload::SetParameter {
                                slot: group,
                                value: ParameterValue::ZERO,
                            },
                        ));
                        continue;
                    }
                    let count = target.instances.get();
                    let mut protected_rows = vec![
                        false;
                        usize::try_from(count).map_err(|_| {
                            ActivationBuildError::CrossingGateLayout
                        })?
                    ];
                    for (identity, slot, until) in held.iter().flatten() {
                        if until.is_none_or(|end| end > event.envelope().time())
                            && reaches(plan, *slot, group)
                        {
                            let row = plan
                                .parameter_row_for_identity(group, identity.index())
                                .ok_or(ActivationBuildError::CrossingGateLayout)?;
                            let offset = row
                                .index()
                                .checked_sub(group.index())
                                .ok_or(ActivationBuildError::CrossingGateLayout)?;
                            *protected_rows
                                .get_mut(offset)
                                .ok_or(ActivationBuildError::CrossingGateLayout)? = true;
                        }
                    }
                    let mut index = 0_usize;
                    while index < protected_rows.len() {
                        if protected_rows[index] {
                            index += 1;
                            continue;
                        }
                        let first = index;
                        while index < protected_rows.len() && !protected_rows[index] {
                            index += 1;
                        }
                        let first = u32::try_from(first)
                            .map_err(|_| ActivationBuildError::CrossingGateLayout)?;
                        let end = u32::try_from(index)
                            .map_err(|_| ActivationBuildError::CrossingGateLayout)?;
                        let span =
                            ParameterInstanceSpan::checked(first, end - first, target.instances)
                                .ok_or(ActivationBuildError::CrossingGateLayout)?;
                        output.push(TimedEvent::new(
                            event.envelope(),
                            EventPayload::ScopedRestore(ScopedParameterRestore::exclusive_gate(
                                group, span,
                            )),
                        ));
                    }
                }
                continue;
            }
            _ => {}
        }
        output.push(event);
    }
    let positions: Vec<_> = output
        .iter()
        .map(|event| PlanPosition::new(event.envelope().time().as_u64()))
        .collect();
    crate::admit::admit_linear(&positions, plan.compiled_event_share())
        .map_err(|source| ActivationBuildError::CrossingGateShare { source })?;
    Ok(output)
}

impl StreamControl {
    pub(super) fn plan_addressed_activation_parent<E: crossing::ActivationInput>(
        &mut self,
        plan: PlanId,
        events: &[E],
        request: ActivationRequest,
        mode: crossing::CrossingMode,
    ) -> Result<Box<TransportActivation>, ActivationBuildError> {
        // **A candidate needs a schedule to be offered to, and one that does not exist yet
        // cannot be created afterwards**: preparing it stamps against the authoritative
        // minter, and an outstanding candidate is exactly what forbids that. Building here
        // would hand back a value whose only legal next step is withdrawal. An independent
        // review found the dead end.
        if !self.has_scheduler {
            return Err(ActivationBuildError::NoSchedule);
        }
        // ADR-0050 clause 8's scope, enforced rather than assumed. Two things go wrong
        // otherwise, and the second is why this refuses on the **store** rather than on the
        // notes it currently holds open. Clause 5's boundary mass release ends a live note
        // without passing through the store, stranding that note's release hold forever. And
        // ADR-0051 clause 6 leaves a gate reached by two producers with no ownership law, so
        // the catch-up's row can cut a live note the activation does not own.
        //
        // **A count of open notes cannot see either.** An offered note-on and its offered
        // release take that count back to zero while both are still queued and neither has
        // rendered — so an activation built there is built over a live note that is about to
        // sound, and its catch-up row can cut it. An independent review found exactly that
        // sequence. A stream that has adopted a store at all is out of scope, which is the
        // conservative reading and the only one the state supports.
        if let Some(store) = self.ingress_store {
            return Err(ActivationBuildError::LiveIngressAdopted { store });
        }
        if plan != self.plan.id() {
            return Err(ActivationBuildError::ForeignPlan {
                expected: self.plan.id(),
                actual: plan,
            });
        }
        // The effective point must exist before anything is stamped for it.
        if next_boundary(request.at).is_none() {
            return Err(ActivationBuildError::BoundaryUnrepresentable { at: request.at });
        }
        let sequence = self
            .last_issued
            .next()
            .ok_or(ActivationBuildError::SequenceExhausted)?;

        // The table as it will be **after** the activation: the schedule in force releases
        // its reservations, because clause 5's boundary release ends its notes.
        let mut minter = self.minter.working_copy()?;
        for identity in &self.outstanding {
            // **The resolution is checked rather than discarded.** This set is what the
            // control believes the schedule in force reserves, and releasing it is a state
            // reconstruction: an entry that does not name a live note means the belief is
            // wrong, and carrying on would either promote a leaked slot or surface later as
            // an over-emission that names the wrong cause. An independent review found the
            // result thrown away.
            //
            // **The refusal is unreachable, and here is the argument rather than a
            // reassurance.** Only `stamp_compiled` writes this set, and it appends exactly
            // what its own list left unpaired — indices it minted into the authoritative
            // table and did not release. Nothing else releases into that table: a candidate
            // is stamped against a *copy*, and promotion replaces the table and this set
            // together, from a copy in which every entry here had already been released. So
            // every recorded occurrence is live until the pair of them moves at once. It is
            // written as a refusal anyway because the alternative is discarding a
            // reconstruction result, which is the rule that brought it here. It has no test,
            // which is stated rather than covered by a fixture that cannot reach it.
            match minter.release(*identity) {
                crate::identity::Resolution::Live => {}
                resolution => {
                    return Err(ActivationBuildError::StaleReservation {
                        identity: *identity,
                        resolution,
                    });
                }
            }
        }

        // Placed against the requested time. Adoption may snap that forward, and clause 1
        // makes the whole stream shift with it rather than the plan position moving.
        let anchor = StreamAnchor::new(request.at, request.position);

        // One pass over the whole stream, and the anchor itself is what separates history
        // from suffix: `locate` already answers "is this before the destination?", so a
        // second comparison here would be a second authority on the same question.
        // Note-ons before the anchor retain their complete address. Keyed releases pair
        // newest-first by node and key (`SOUND-INV-025`); exact releases pair by their
        // reference. Neither walk may erase that distinction. Which side
        // that note-on is on is what decides whether the release belongs in the suffix at
        // all — and a table keyed by node alone would let a key opened after the anchor
        // absorb the release of one opened before it, which `stamp_into` then refuses as
        // unmatched. An independent review found the mismatch.
        // How many notes the history has open at once, against what the producer admits.
        // The history never reaches `stamp_into`, so without this a timeline the producer was
        // never entitled to emit would still decide which crossing releases the suffix omits —
        // and `plan_activation` would accept a stream that preparing refuses. An independent
        // review found the asymmetry.
        let admitted_notes = self
            .plan
            .compiled_note_producer()
            .and_then(|producer| {
                self.plan
                    .note_producer_ranges()
                    .get(producer.as_u16() as usize)
                    .copied()
            })
            .map_or(0, crate::quantities::HeldNoteCount::get);
        // ADR-0058 and `SOUND-INV-025` in one place: `OpenNotes` pairs by the complete
        // address and steals under the plan's policy when a
        // producer is full. Two books, because the boundary release ends every history note
        // at the anchor: the suffix begins with nothing sounding, so it must not see the
        // history's notes as held, while a release in the suffix must still learn that its
        // note-on lies before the anchor.
        let policy = self.plan.stealing();
        let mut before_anchor: crate::schedule::OpenNotes<()> =
            crate::schedule::OpenNotes::new(admitted_notes, policy);
        let mut in_suffix: crate::schedule::OpenNotes<()> =
            crate::schedule::OpenNotes::new(admitted_notes, policy);
        let mut released_after_steal = 0_usize;
        let mut omitted_expressions = 0_usize;
        let mut placed = Vec::with_capacity(events.len());
        // Where each placed event came from in the caller's admitted stream. The suffix drops
        // history and crossing-note releases, so a stamping error's index would otherwise name
        // a position in a list the caller has never seen — an independent review found it
        // reporting the fourth event of a stream as its first.
        let mut sources = Vec::with_capacity(events.len());
        let mut omitted_releases = 0_usize;
        // ADR-0051. The last write before the destination, per prepared target. Note edges
        // write here too: a gate raised by automation and then dropped by a note-off before
        // the destination must be restored **low**, and a history that saw only
        // `SetParameter` would restore the raised value the note-off had undone.
        let mut values: Vec<Option<crate::quantities::ParameterValue>> =
            vec![None; self.plan.parameter_targets().len()];
        // Which prepared rows each note slot's gate is, resolved once by **physical**
        // `(node, control)` rather than by slot. Two prepared parameters aliasing one gate
        // would otherwise disagree — one forced low, a later one restoring what it read —
        // and whichever published last would win.
        let mut controllers = vec![None; self.plan.parameter_targets().len()];
        let gate_rows = gate_rows_parent(&self.plan);
        // Note-ons still unpaired at the anchor, per note slot. Kept apart from
        // `before_anchor`, which the suffix decrements as it omits crossing releases: reusing
        // one counter for both erases the record that the note was open there, and the seek
        // then re-opens a gate nothing will lower.
        let mut open_at_anchor = vec![0_u32; self.plan.note_targets().len()];

        for (event_index, event) in events.iter().copied().enumerate() {
            let time = match anchor.locate(event.position()) {
                Located::At(time) => time,
                Located::BeforeAnchor => {
                    // History. Only the note depth is read from it: what a locate restores
                    // to a parameter target is clause 7's catch-up batch, which this slice
                    // does not build.
                    match event.addressed() {
                        StampPayload::CrossingGate(_) => {
                            return Err(ActivationBuildError::CrossingGateLayout);
                        }
                        StampPayload::Controller(change) => {
                            if let Some(entry) =
                                controllers.get_mut(change.slot().parameter().index())
                            {
                                *entry = change.value();
                            }
                        }
                        StampPayload::SetParameter { slot, value } => {
                            if let Some(entry) = values.get_mut(slot.index()) {
                                *entry = Some(value);
                            }
                        }
                        // A bend in the history moves a note the boundary release ends; the
                        // catch-up restores the destination's override, never a note's own
                        // layer, so there is nothing of it to carry.
                        StampPayload::Bend { .. } | StampPayload::Expression { .. } => {}
                        StampPayload::NoteOn { note, velocity, .. } => {
                            let NoteAddress { slot, key, .. } = note;
                            require_note_producer(&self.plan, event_index)?;
                            write_gate(
                                &mut values,
                                &gate_rows,
                                slot,
                                crate::quantities::ParameterValue::ONE,
                            );
                            write_magnitudes(
                                &mut values,
                                &self.plan,
                                slot,
                                key,
                                velocity,
                                crate::articulation::NoteLane::FIRST,
                            );
                            if let Some(depth) = open_at_anchor.get_mut(slot.index()) {
                                *depth = depth.saturating_add(1);
                            }
                            match before_anchor.open_at(event.position().as_u64(), note, ()) {
                                crate::schedule::Opened::Admitted => {}
                                // The book's `Refused` is the minter's over-emission, which
                                // the history never reaches `stamp_into` to have reported —
                                // so it is reported here, with the minter's own cause.
                                crate::schedule::Opened::Refused => {
                                    return Err(ActivationBuildError::Stamp(
                                        SchedulePrepareError::Identity {
                                            event_index,
                                            source:
                                                crate::identity::IdentityError::ProducerOverEmitted {
                                                    producer: self
                                                        .plan
                                                        .compiled_note_producer()
                                                        .unwrap_or(ProducerId::new(0)),
                                                    admitted:
                                                        crate::quantities::HeldNoteCount::measured(
                                                            admitted_notes,
                                                        ),
                                                },
                                        },
                                    ));
                                }
                                // ADR-0058: the taken note ended before the anchor. Its gate
                                // row is lowered as its own release would have lowered it —
                                // unless the new note shares the node, whose gate stays up.
                                crate::schedule::Opened::Stole(victim) => {
                                    if victim.slot != slot {
                                        write_gate(
                                            &mut values,
                                            &gate_rows,
                                            victim.slot,
                                            crate::quantities::ParameterValue::ZERO,
                                        );
                                    }
                                    if let Some(depth) = open_at_anchor.get_mut(victim.slot.index())
                                    {
                                        *depth = depth.saturating_sub(1);
                                    }
                                }
                            }
                        }
                        StampPayload::NoteOff { note } => {
                            let slot = note.slot;
                            require_note_producer(&self.plan, event_index)?;
                            match before_anchor.close_at(event.position().as_u64(), note) {
                                crate::schedule::Closed::Paired(_) => {}
                                // ADR-0058 clause 5: the note was taken before this release
                                // arrived; nothing to lower, and the release is counted.
                                crate::schedule::Closed::DroppedAfterSteal(()) => {
                                    released_after_steal = released_after_steal.saturating_add(1);
                                    continue;
                                }
                                // Nothing to pair it with, on either side. `AdmittedCompiledStream`
                                // does not check pairing, and the suffix stamper never sees this
                                // event — so tolerating it here would turn a malformed timeline
                                // into a successful activation. Clause 5 omits a release whose
                                // note-on **precedes the anchor**, which this is not.
                                crate::schedule::Closed::Unmatched => {
                                    return Err(ActivationBuildError::Stamp(
                                        SchedulePrepareError::UnmatchedRelease { event_index },
                                    ));
                                }
                            }
                            write_gate(
                                &mut values,
                                &gate_rows,
                                slot,
                                crate::quantities::ParameterValue::ZERO,
                            );
                            if let Some(depth) = open_at_anchor.get_mut(slot.index()) {
                                *depth = depth.saturating_sub(1);
                            }
                        }
                    }
                    continue;
                }
                Located::Unrepresentable => {
                    return Err(ActivationBuildError::TimeUnrepresentable {
                        event_index,
                        position: event.position(),
                    });
                }
            };

            match event.addressed() {
                StampPayload::CrossingGate(_) => {
                    return Err(ActivationBuildError::CrossingGateLayout);
                }
                StampPayload::NoteOn { note, .. } => {
                    // The suffix's own steals are `stamp_into`'s to perform; the book here
                    // only has to agree with it about which notes are open, which it does by
                    // holding the same rule.
                    let _ = in_suffix.open_at(event.position().as_u64(), note, ());
                }
                StampPayload::NoteOff { note } => {
                    let slot = note.slot;
                    // Paired in the suffix, or the release of a note the suffix's own steal
                    // took: either way `stamp_into` handles it, the latter by dropping and
                    // counting it.
                    let paired_here = !matches!(
                        in_suffix.close_at(event.position().as_u64(), note),
                        crate::schedule::Closed::Unmatched
                    );
                    // Asked once: a close that pairs removes the entry, so asking twice would
                    // read the second answer off an emptied book.
                    let crossing = if paired_here {
                        crate::schedule::Closed::Unmatched
                    } else {
                        before_anchor.close_at(event.position().as_u64(), note)
                    };
                    if let crate::schedule::Closed::DroppedAfterSteal(()) = crossing {
                        // ADR-0058 clause 5: its note was taken before the anchor. No note
                        // is sounding to end and no gate is owed — the taken voice's gate
                        // belongs to the note that took it — so the release is dropped and
                        // counted, not turned into a gate-down.
                        released_after_steal = released_after_steal.saturating_add(1);
                        continue;
                    } else if matches!(crossing, crate::schedule::Closed::Paired(_)) {
                        omitted_releases = omitted_releases.saturating_add(1);
                        // ADR-0051 clause 5: what is omitted is the note **contract**, not
                        // the gate write the plan authored. Dropping both leaves a gate that
                        // automation can raise after the destination with nothing left in the
                        // stream able to lower it — a note sounding that playing through
                        // would have ended. The identity goes; the gate write stays, at the
                        // release's own position.
                        let restore =
                            crate::render::ScopedParameterRestore::crossing_gate(&self.plan, slot)
                                .ok_or(ActivationBuildError::NoteGateNotPrepared {
                                    event_index,
                                    slot,
                                })?;
                        placed.push(crossing::ActivationEvent::crossing(time, restore));
                        sources.push(event_index);
                        continue;
                    }
                    // Neither side has a note-on for it. That is a malformed list rather
                    // than a seek, and stamping refuses it by name.
                }
                StampPayload::SetParameter { .. } | StampPayload::Controller(_) => {}
                // A bend of a note the suffix opened is stamped there; one whose note-on
                // precedes the anchor moves a note the boundary release ended, and is
                // omitted and counted, as its release would be.
                StampPayload::Bend { note, .. } | StampPayload::Expression { note, .. } => {
                    let now = event.position().as_u64();
                    if in_suffix.find_at(now, note).is_none()
                        && !in_suffix.taken_at(note)
                        && (before_anchor.find_at(now, note).is_some()
                            || before_anchor.taken_at(note))
                    {
                        omitted_expressions = omitted_expressions.saturating_add(1);
                        continue;
                    }
                }
            }
            placed.push(crossing::ActivationEvent::addressed(
                time,
                event.addressed(),
            ));
            sources.push(event_index);
        }

        // ADR-0046 clause 4, and **against what repeats** — which is neither the stream this
        // candidate was derived from nor the suffix it carries. This is `admit_loop`'s first
        // caller: an interval reaches the offer candidate only through here, so "already
        // admitted" is a fact about the value rather than a rule someone has to remember.
        //
        // Judging the *suffix this candidate carries* misses events in
        // `[loop_start, request.position)`: the first pass skips them because it enters the
        // loop late, but every wrap after it re-anchors at the loop's start and plays them.
        // What repeats is a pass anchored at `loop_start`, so that is what is derived here.
        //
        // Judging the *original stream* would be harmless rather than wrong, and saying so is
        // the correction a merge review forced: `admit_loop` filters its input to the interval
        // before extending it, so history outside the loop cannot reach the window either way.
        // An earlier revision of this comment claimed that history was the discriminator, and
        // built a test on it that could not fail.
        //
        // **Two rules from two records, over one derived pass.** ADR-0046 clause 4 bounds the
        // pass's events per quantum against the compiled share; `SOUND-INV-017` bounds the
        // notes it holds at once against what the compiled producer is admitted for. Neither
        // implies the other. The second is the same rule the history walk above and
        // `stamp_into` below already apply to their own timelines; the pass a wrap replays is
        // a third, and it had no enforcement point — so a loop needing more identity than the
        // producer holds could be recorded here and would over-emit at its first real wrap.
        if let Some(interval) = request.loop_interval {
            let repeating = self.repeating_pass_parent(events, interval);
            crate::admit::admit_loop(
                &repeating.positions,
                interval.start(),
                interval.end(),
                self.plan.compiled_event_share(),
            )
            .map_err(|source| ActivationBuildError::Loop {
                start: interval.start(),
                end: interval.end(),
                source,
            })?;
            // **Only where a producer exists to be measured against.** With none declared,
            // `admitted_notes` is zero and a pass holding any note would be refused as one
            // the producer admits nothing of — which is a different fact from there being no
            // producer at all, and it would classify one invalid note two ways depending on
            // whether a loop was supplied. That refusal has owners already:
            // `require_note_producer` above for a note in the history, and `stamp_into` below
            // for one in the suffix. An independent review found the misreport.
            if self.plan.compiled_note_producer().is_some() {
                crate::admit::admit_loop_polyphony(
                    repeating.peak,
                    crate::quantities::HeldNoteCount::measured(admitted_notes),
                    interval,
                )
                .map_err(|source| ActivationBuildError::Loop {
                    start: interval.start(),
                    end: interval.end(),
                    source,
                })?;
            }
        }

        // ADR-0051 clause 1. A gate held open by a note contract at the destination is owed
        // `ZERO`, whatever the last write before that position was. The boundary mass release
        // lowers it and the batch is published **after** those gate-downs, so a batch carrying
        // the raised value would re-raise it — and because a gate is edge-triggered, that pair
        // is a rising edge that restarts an envelope no note contract stands behind.
        //
        // **The predicate is the destination-open contract, not the mass release's scope.** A
        // forward seek can land inside a note the retired stream never sounded, and that gate
        // must still be low. The producer scope the clause also names holds structurally here
        // rather than as a branch: **no stream that can activate has a live ingress store**,
        // because `plan_activation` refuses once one is adopted and `latch_store` refuses
        // while a candidate is outstanding. So every contract this walk sees is the compiled
        // producer's. Phase 3's live ingress made those checks necessary rather than leaving
        // this as a fact about what the crate happened to contain. The store check is
        // intentionally not a count of notes currently open — that count goes to zero while
        // both edges of a live note are still queued.
        for (index, depth) in open_at_anchor.iter().copied().enumerate() {
            if depth == 0 {
                continue;
            }
            let Some(rows) = gate_rows.get(index) else {
                continue;
            };
            for row in rows {
                if let Some(entry) = values.get_mut(*row) {
                    *entry = Some(crate::quantities::ParameterValue::ZERO);
                }
            }
        }
        for address in self.plan.parameter_addresses() {
            let Some(target) = self.plan.parameter_targets().get(address.slot.index()) else {
                continue;
            };
            if target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                && (values
                    .get(address.slot.index())
                    .copied()
                    .flatten()
                    .unwrap_or(target.base)
                    != crate::quantities::ParameterValue::ZERO
                    || controllers
                        .get(address.slot.index())
                        .copied()
                        .flatten()
                        .is_some())
            {
                return Err(ActivationBuildError::NoteContextHistory { slot: address.slot });
            }
        }
        let catch_up = self.catch_up_parent(request.at, &values, &controllers);

        let stamped = crate::schedule::commit(&mut minter, &self.plan, self.epoch, &placed)
            .map_err(|error| ActivationBuildError::Stamp(rebase(error, &sources)))?;
        let events = if mode == crossing::CrossingMode::Expand {
            expand_parent(&self.plan, stamped.events)?
        } else {
            stamped.events
        };
        let outstanding = stamped.outstanding;
        let ended = vec![None; self.index_space_parent()];

        self.last_issued = sequence;
        self.live_candidates = self.live_candidates.saturating_add(1);
        Ok(Box::new(TransportActivation {
            epoch: self.epoch,
            sequence,
            supersedes: self.in_force,
            requested: request.at,
            position: request.position,
            events,
            outstanding,
            minter,
            omitted_releases,
            omitted_expressions,
            released_after_steal: released_after_steal.saturating_add(stamped.released_after_steal),
            expressions_after_steal: stamped.expressions_after_steal,
            catch_up,
            loop_interval: request.loop_interval,
            producers: self.note_producers_parent(),
            ended,
            late: false,
            effective: None,
            retired: None,
        }))
    }

    fn catch_up_parent(
        &self,
        at: SampleTime,
        values: &[Option<crate::quantities::ParameterValue>],
        controllers: &[Option<crate::quantities::ParameterValue>],
    ) -> Vec<crate::render::TimedEvent> {
        // One row per **addressable** parameter: a group's rows are its voice instances, and
        // the renderer fans the restored write out over them (`P06-S001`), so the batch is
        // the address count — the figure the catch-up share admits.
        let targets = self.plan.parameter_targets();
        let addresses = self.plan.parameter_addresses();
        let mut batch = Vec::with_capacity(addresses.len());
        for address in addresses {
            let index = address.slot.index();
            let Some(target) = targets.get(index) else {
                continue;
            };
            let value = if matches!(
                self.plan.prepared_for_node(target.node),
                Some(crate::node::kernels::PreparedNode::NoteSource)
            ) {
                // An activation ends occurrences; their source state is not resumed.
                target.base
            } else {
                values.get(index).copied().flatten().unwrap_or(target.base)
            };
            batch.push(crate::render::TimedEvent::new(
                crate::render::EventEnvelope::new(
                    self.epoch,
                    at,
                    crate::time::TimeSource::Compiled,
                ),
                self.plan.resolve_controller(address.node).map_or(
                    crate::render::EventPayload::SetParameter {
                        slot: address.slot,
                        value,
                    },
                    |slot| {
                        crate::render::EventPayload::RestoreController(
                            crate::controller::ControllerRestore {
                                slot,
                                override_value: value,
                                controller: controllers.get(index).copied().flatten(),
                            },
                        )
                    },
                ),
            ));
        }
        batch
    }

    fn repeating_pass_parent<E: crossing::ActivationInput>(
        &self,
        events: &[E],
        interval: LoopInterval,
    ) -> RepeatingPass {
        let mut positions = Vec::with_capacity(events.len());
        // Open on edges by complete address, on each side of the loop's start. Two tables rather
        // than one, because a release consults them in order and a shared counter could not
        // say which side the note it pairs with is on.
        // Two books, as the anchored walk keeps: the wrap's mass release ends every note the
        // previous pass opened, so the pass a wrap replays begins with nothing held — a note
        // opened before the loop is there only so a release inside it can be told apart from
        // an unmatched one, and never counts toward the producer's capacity. The outside
        // book therefore has no capacity to fill and never steals.
        let admitted = self
            .plan
            .compiled_note_producer()
            .and_then(|producer| {
                self.plan
                    .note_producer_ranges()
                    .get(producer.as_u16() as usize)
                    .copied()
            })
            .map_or(0, crate::quantities::HeldNoteCount::get);
        let mut before: crate::schedule::OpenNotes<()> =
            crate::schedule::OpenNotes::new(u32::MAX, crate::ir::StealingPolicy::None);
        let mut inside: crate::schedule::OpenNotes<()> =
            crate::schedule::OpenNotes::new(admitted, self.plan.stealing());
        let mut live = 0_u32;
        let mut peak = 0_u32;
        for event in events.iter().copied() {
            let position = event.position();
            if position < interval.start() {
                match event.addressed() {
                    StampPayload::NoteOn { note, .. } => {
                        let _ = before.open_at(position.as_u64(), note, ());
                    }
                    StampPayload::NoteOff { note } => {
                        let _ = before.close_at(position.as_u64(), note);
                    }
                    StampPayload::CrossingGate(_)
                    | StampPayload::Controller(_)
                    | StampPayload::SetParameter { .. }
                    | StampPayload::Bend { .. }
                    | StampPayload::Expression { .. } => {}
                }
                continue;
            }
            if position >= interval.end() {
                break;
            }
            match event.addressed() {
                StampPayload::NoteOn { note, .. } => {
                    let NoteAddress { slot, key, .. } = note;
                    positions.push(position);
                    match inside.open_at(position.as_u64(), note, ()) {
                        // A steal ends one note as it starts another: the count is unmoved.
                        // Its **expansion** is charged where it lands (ADR-0058 clause 7): a
                        // retrigger is a release beside the note-on, and a fade-then-start
                        // is a reset and the note-on `fade` frames later, with the note's
                        // release displaced likewise. An independent read found only the
                        // authored position charged.
                        crate::schedule::Opened::Stole(victim) => {
                            match crate::schedule::OpenNotes::steal_shape(
                                self.plan.stealing(),
                                &victim,
                                slot,
                                key,
                            ) {
                                crate::schedule::StealShape::Retrigger => positions.push(position),
                                crate::schedule::StealShape::FadeThenStart(fade) => {
                                    inside.delay_newest(fade);
                                    if let Ok(starts) = position.checked_add(fade) {
                                        positions.push(starts);
                                        positions.push(starts);
                                    }
                                }
                            }
                        }
                        // Admitted, or refused — and a refused note-on still raises the peak
                        // rather than being dropped here: pairing and admission have owners,
                        // and a second authority is how the two come to disagree.
                        crate::schedule::Opened::Admitted | crate::schedule::Opened::Refused => {
                            live = live.saturating_add(1);
                            peak = peak.max(live);
                        }
                    }
                }
                StampPayload::NoteOff { note } => {
                    match inside.close_at(position.as_u64(), note) {
                        crate::schedule::Closed::Paired(note) => {
                            live = live.saturating_sub(1);
                            // Where the release lands, displaced with a delayed note.
                            if let Ok(ends) = position.checked_add(note.delay) {
                                positions.push(ends);
                            }
                        }
                        crate::schedule::Closed::DroppedAfterSteal(()) => {}
                        crate::schedule::Closed::Unmatched => {
                            positions.push(position);
                            let _ = before.close_at(position.as_u64(), note);
                        }
                    }
                }
                StampPayload::CrossingGate(_)
                | StampPayload::Controller(_)
                | StampPayload::SetParameter { .. }
                | StampPayload::Bend { .. }
                | StampPayload::Expression { .. } => {
                    positions.push(position);
                }
            }
        }
        RepeatingPass {
            positions,
            peak: crate::quantities::HeldNoteCount::measured(peak),
        }
    }

    fn note_producers_parent(&self) -> Vec<ProducerId> {
        let Some(compiled) = self.plan.compiled_note_producer() else {
            return Vec::new();
        };
        let admits = self
            .plan
            .note_producer_ranges()
            .get(compiled.as_u16() as usize)
            .copied()
            .is_some_and(|range| range.get() > 0);
        if admits { vec![compiled] } else { Vec::new() }
    }

    fn index_space_parent(&self) -> usize {
        self.plan
            .note_producer_ranges()
            .iter()
            .map(|range| range.get() as usize)
            .sum()
    }
}
