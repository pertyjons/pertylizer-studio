//! Frozen pre-bounded history/suffix/stamp methods, test-only semantic oracle.
use super::*;
impl MixedStreamControl {
    pub(super) fn prepare_history_original(
        &self,
        requested: SampleTime,
        position: PlanPosition,
    ) -> Result<MixedHistoryCandidate, MixedHistoryPrepareError> {
        if super::next_boundary(requested).is_none() {
            return Err(MixedHistoryPrepareError::BoundaryUnrepresentable { at: requested });
        }
        let plan = &self.plan;
        let stream = self.stream.events();
        let prefix_end = stream.partition_point(|event| event.position() < position);
        let capacity = self.compiled_span.len;
        let mut book = OpenNotes::new(capacity, crate::ir::StealingPolicy::None);
        let mut values = vec![None; plan.parameter_targets().len()];
        let gates = super::gate_rows(plan)?;
        for (event_index, event) in stream.iter().take(prefix_end).enumerate() {
            match event.payload() {
                StampPayload::NoteOn { note, velocity, .. } => {
                    let NoteAddress { slot, key, .. } = note;
                    match book.open_at(event.position().as_u64(), note, ()) {
                        Opened::Admitted => {}
                        Opened::Refused | Opened::Stole(_) => {
                            return Err(MixedHistoryPrepareError::ProducerCapacity { event_index });
                        }
                    }
                    super::write_gate(&mut values, &gates, slot, ParameterValue::ONE);
                    super::write_magnitudes(&mut values, plan, slot, key, velocity);
                }
                StampPayload::NoteOff { note } => {
                    let slot = note.slot;
                    if !matches!(
                        book.close_at(event.position().as_u64(), note),
                        Closed::Paired(_)
                    ) {
                        return Err(MixedHistoryPrepareError::UnmatchedRelease { event_index });
                    }
                    super::write_gate(&mut values, &gates, slot, ParameterValue::ZERO);
                }
                // An occurrence's expression and bend end at the boundary. The initial
                // token pairing already checked their pairing with a note.
                StampPayload::Expression { .. } | StampPayload::Bend { .. } => {}
                StampPayload::CrossingGate(_)
                | StampPayload::Controller(_)
                | StampPayload::SetParameter { .. } => {
                    return Err(MixedHistoryPrepareError::UnexpectedWriter { event_index });
                }
            }
        }
        let open_at_destination = book.entries();
        let open_count = HeldNoteCount::measured(
            u32::try_from(open_at_destination.len())
                .map_err(|_| MixedHistoryPrepareError::OpenCountUnrepresentable)?,
        );
        for open in &open_at_destination {
            super::write_gate(&mut values, &gates, open.slot, ParameterValue::ZERO);
        }
        let groups = self.partition.restoration_groups();
        let mut restoration = Vec::with_capacity(groups.len());
        for group in groups {
            let slot = group.parameter();
            let target = plan
                .parameter_targets()
                .get(slot.index())
                .ok_or(MixedHistoryPrepareError::Partition)?;
            if slot.plan() != plan.id() {
                return Err(MixedHistoryPrepareError::Partition);
            }
            let value = if matches!(
                plan.prepared_for_node(target.node),
                Some(crate::node::kernels::PreparedNode::NoteSource)
            ) {
                target.base
            } else {
                values
                    .get(slot.index())
                    .copied()
                    .flatten()
                    .unwrap_or(target.base)
            };
            let scoped = if target.controller {
                ScopedParameterRestore::controller_for(*group, value, None)
            } else {
                ScopedParameterRestore::override_for(*group, value)
            };
            restoration.push(TimedEvent::new(
                EventEnvelope::new(self.epoch, requested, TimeSource::Compiled),
                EventPayload::ScopedRestore(scoped),
            ));
        }
        let restoration_count = EventCount::measured(
            u32::try_from(restoration.len())
                .map_err(|_| MixedHistoryPrepareError::RestorationCountUnrepresentable)?,
        );
        Ok(MixedHistoryCandidate {
            plan: plan.id(),
            epoch: self.epoch,
            table: self.table,
            requested,
            position,
            prefix_end,
            book,
            open_at_destination,
            open_count,
            restoration,
            restoration_count,
            off_thread: PhantomData,
        })
    }
    pub(super) fn prepare_suffix_until_original(
        &self,
        candidate: MixedHistoryCandidate,
        end: Option<PlanPosition>,
    ) -> Result<MixedSuffixCandidate, Box<(MixedSuffixPrepareError, MixedHistoryCandidate)>> {
        if candidate.plan != self.plan.id()
            || candidate.epoch != self.epoch
            || candidate.table != self.table
        {
            return Err(Box::new((
                MixedSuffixPrepareError::ForeignCandidate,
                candidate,
            )));
        }
        let stream = self.stream.events();
        if candidate.prefix_end
            != stream.partition_point(|event| event.position() < candidate.position)
        {
            return Err(Box::new((
                MixedSuffixPrepareError::PrefixMismatch,
                candidate,
            )));
        }
        let mut book = candidate.book.clone();
        let mut suffix = OpenNotes::new(self.compiled_span.len, crate::ir::StealingPolicy::None);
        let mut included = Vec::with_capacity(stream.len() - candidate.prefix_end);
        let mut omitted_releases = 0_usize;
        let mut omitted_expressions = 0_usize;
        for (event_index, event) in stream
            .iter()
            .enumerate()
            .skip(candidate.prefix_end)
            .take_while(|(_, event)| end.is_none_or(|end| event.position() < end))
        {
            let now = event.position().as_u64();
            let refused = match event.payload() {
                StampPayload::NoteOn { note, .. } => {
                    if matches!(suffix.open_at(now, note, ()), Opened::Admitted) {
                        None
                    } else {
                        Some(MixedSuffixPrepareError::ProducerCapacity { event_index })
                    }
                }
                StampPayload::NoteOff { note } => {
                    if matches!(suffix.close_at(now, note), Closed::Paired(_)) {
                        None
                    } else if matches!(book.close_at(now, note), Closed::Paired(_)) {
                        omitted_releases += 1;
                        continue;
                    } else {
                        Some(MixedSuffixPrepareError::UnmatchedRelease { event_index })
                    }
                }
                StampPayload::Expression { note, .. } | StampPayload::Bend { note, .. } => {
                    if suffix.find_at(now, note).is_some() {
                        None
                    } else if book.find_at(now, note).is_some() {
                        omitted_expressions += 1;
                        continue;
                    } else {
                        Some(MixedSuffixPrepareError::UnmatchedExpression { event_index })
                    }
                }
                StampPayload::CrossingGate(_)
                | StampPayload::Controller(_)
                | StampPayload::SetParameter { .. } => {
                    Some(MixedSuffixPrepareError::UnexpectedWriter { event_index })
                }
            };
            if let Some(error) = refused {
                return Err(Box::new((error, candidate)));
            }
            included.push(event_index);
        }
        let counts = (
            u32::try_from(included.len()),
            u32::try_from(omitted_releases),
            u32::try_from(omitted_expressions),
        );
        let (Ok(included_count), Ok(omitted_releases), Ok(omitted_expressions)) = counts else {
            return Err(Box::new((
                MixedSuffixPrepareError::CountUnrepresentable,
                candidate,
            )));
        };
        let mut history = candidate;
        history.book = book;
        Ok(MixedSuffixCandidate {
            end,
            history,
            included,
            included_count: EventCount::measured(included_count),
            omitted_releases: EventCount::measured(omitted_releases),
            omitted_expressions: EventCount::measured(omitted_expressions),
        })
    }
    pub(super) fn stamp_events_original(
        &self,
        suffix: &MixedSuffixCandidate,
    ) -> Result<MixedStampedEvents, MixedStampPrepareError> {
        let history = &suffix.history;
        if history.plan != self.plan.id()
            || history.epoch != self.epoch
            || history.table != self.table
        {
            return Err(MixedStampPrepareError::ForeignCandidate);
        }
        let stream = self.stream.events();
        if suffix.included_count.as_usize() != Some(suffix.included.len()) {
            return Err(MixedStampPrepareError::CountUnrepresentable);
        }
        let anchor = StreamAnchor::new(history.requested, history.position);
        let mut placed = Vec::with_capacity(suffix.included.len());
        let mut previous = None;
        for &event_index in &suffix.included {
            let Some(event) = stream.get(event_index) else {
                return Err(MixedStampPrepareError::InvalidSelection { event_index });
            };
            if event_index < history.prefix_end || previous.is_some_and(|last| event_index <= last)
            {
                return Err(MixedStampPrepareError::InvalidSelection { event_index });
            }
            previous = Some(event_index);
            let time = match anchor.locate(event.position()) {
                Located::At(time) => time,
                Located::BeforeAnchor => {
                    return Err(MixedStampPrepareError::Schedule(
                        SchedulePrepareError::BeforeAnchor {
                            event_index,
                            position: event.position(),
                            anchor: anchor.position(),
                        },
                    ));
                }
                Located::Unrepresentable => {
                    return Err(MixedStampPrepareError::Schedule(
                        SchedulePrepareError::TimeUnrepresentable {
                            event_index,
                            position: event.position(),
                        },
                    ));
                }
            };
            placed.push(PlacedInputEvent::new(time, event.payload()));
        }
        if history.restoration_count.as_usize() != Some(history.restoration.len())
            || history.restoration.iter().any(|event| {
                event.envelope().time() != history.requested
                    || event.envelope().epoch() != history.epoch
                    || !matches!(event.payload(), EventPayload::ScopedRestore(_))
            })
        {
            return Err(MixedStampPrepareError::InvalidRestoration);
        }

        // The boundary release ends every old compiled occurrence on audio before
        // this list publishes, so pairing starts from an empty scratch occupancy.
        // No old reservation, copy or generation is consulted or changed.
        let tokenized = tokenize_compiled(
            &self.plan,
            self.compiled_producer,
            self.compiled_span,
            self.epoch,
            &placed,
        )
        .map_err(|error| match error {
            MixedTokenizeError::Schedule(error) => {
                MixedStampPrepareError::Schedule(super::rebase(error, &suffix.included))
            }
            MixedTokenizeError::UnexpectedWriter { event_index } => {
                MixedStampPrepareError::InvalidSelection {
                    event_index: suffix
                        .included
                        .get(event_index)
                        .copied()
                        .unwrap_or(event_index),
                }
            }
        })?;
        let outstanding_count = HeldNoteCount::measured(
            u32::try_from(tokenized.open.len())
                .map_err(|_| MixedStampPrepareError::CountUnrepresentable)?,
        );
        let mut events = Vec::with_capacity(history.restoration.len() + tokenized.events.len());
        for event in &history.restoration {
            let EventPayload::ScopedRestore(scoped) = event.payload() else {
                return Err(MixedStampPrepareError::InvalidRestoration);
            };
            events.push(MixedCompiledEvent::new(
                event.envelope(),
                MixedCompiledPayload::Restore(scoped),
            ));
        }
        events.extend(tokenized.events);
        check_mixed_event_order(&events)?;
        let event_count = EventCount::measured(
            u32::try_from(events.len())
                .map_err(|_| MixedStampPrepareError::CountUnrepresentable)?,
        );
        Ok(MixedStampedEvents {
            anchor,
            events,
            event_count,
            outstanding: tokenized.open,
            outstanding_count,
        })
    }
}
