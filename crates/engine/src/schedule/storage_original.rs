//! Frozen shared lifecycle from f91982b5; imports/type/caller/visibility adapters only.
use super::*;
use crate::time::{AnchorPhase, QUANTUM_FRAMES};
pub(super) struct OriginalOpenNotes<T> {
    pub(super) entries: Vec<OpenNote<T>>,
    /// Notes taken by a steal whose own release is still to come, with the tag they had.
    pub(super) stolen: Vec<OpenNote<T>>,
    pub(super) capacity: u32,
    pub(super) policy: crate::ir::StealingPolicy,
}

impl<T: Copy> OriginalOpenNotes<T> {
    pub(crate) fn new(capacity: u32, policy: crate::ir::StealingPolicy) -> Self {
        Self {
            entries: Vec::new(),
            stolen: Vec::new(),
            capacity,
            policy,
        }
    }

    /// Forget every note whose displaced release has passed: its voice is free again.
    fn purge(&mut self, now: u64) {
        self.entries
            .retain(|open| open.ends.is_none_or(|ends| ends > now));
    }

    /// Whether a held note's voice may be taken at `now`: it has started, and it is not in
    /// the tail before a displaced release. A voice committed to a note that has not yet
    /// started, or to one ending shortly, is not taken — taking it would put two notes on
    /// one instance, the deferred start of one clobbering the other. An independent read
    /// found both cases open.
    fn eligible(open: &OpenNote<T>, now: u64) -> bool {
        open.starts <= now && open.ends.is_none()
    }

    /// Open a keyed note at `now`, stealing under the policy if every index is held.
    pub(crate) fn open(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
        tag: T,
    ) -> Opened<T> {
        self.open_at(now, NoteAddress::keyed(slot, key), tag)
    }

    /// Open the note `address` names at `now`, stealing under the policy if every index is
    /// held. The victim is the policy's: a reference never decides which voice is taken.
    pub(crate) fn open_at(&mut self, now: u64, address: NoteAddress, tag: T) -> Opened<T> {
        self.purge(now);
        let NoteAddress {
            slot,
            key,
            reference,
        } = address;
        let entry = OpenNote {
            slot,
            key,
            reference,
            tag,
            delay: crate::time::FrameCount::ZERO,
            opened: now,
            starts: now,
            ends: None,
        };
        if (self.entries.len() as u64) < u64::from(self.capacity) {
            self.entries.push(entry);
            return Opened::Admitted;
        }
        let oldest = self
            .entries
            .iter()
            .position(|open| Self::eligible(open, now));
        let victim = match self.policy {
            crate::ir::StealingPolicy::None => return Opened::Refused,
            // ADR-0058 clause 3: the earliest note-on among the voices that may be taken.
            crate::ir::StealingPolicy::Oldest { .. } => oldest,
            // The newest held note on the same node and key, else the oldest.
            crate::ir::StealingPolicy::SameNote { .. } => self
                .entries
                .iter()
                .rposition(|open| open.slot == slot && open.key == key && Self::eligible(open, now))
                .or(oldest),
        };
        let Some(victim) = victim else {
            // Nothing may be taken: every voice is waiting to start or to end. Refused, as
            // an over-emission is.
            return Opened::Refused;
        };
        let taken = self.entries.remove(victim);
        self.stolen.push(taken);
        self.entries.push(entry);
        Opened::Stole(taken)
    }

    /// Release the newest open note on the slot with the key, at `now`.
    ///
    /// The entry stays until its displaced release has passed, still holding its voice, so a
    /// note-on in between finds the voice committed rather than free.
    pub(crate) fn close(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Closed<T> {
        self.close_at(now, NoteAddress::keyed(slot, key))
    }

    /// Release the newest open note `address` names, at `now` — for an exact address, the
    /// one note its reference opened, or that note's steal record.
    pub(crate) fn close_at(&mut self, now: u64, address: NoteAddress) -> Closed<T> {
        self.purge(now);
        if let Some(position) = self
            .entries
            .iter()
            .rposition(|open| open.is_addressed_by(address) && open.ends.is_none())
            && let Some(open) = self.entries.get_mut(position)
        {
            open.ends = Some(now.saturating_add(open.delay.as_u64()));
            return Closed::Paired(*open);
        }
        if let Some(position) = self
            .stolen
            .iter()
            .position(|open| open.is_addressed_by(address))
        {
            return Closed::DroppedAfterSteal(self.stolen.remove(position).tag);
        }
        Closed::Unmatched
    }

    /// The newest note on the slot with the key that a per-note event may address at `now`:
    /// open, or released and still in the tail before its displaced release.
    pub(crate) fn find(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> Option<OpenNote<T>> {
        self.find_at(now, NoteAddress::keyed(slot, key))
    }

    /// The newest note `address` names that a per-note event may address at `now`. An exact
    /// address finds its own entry, in its tail too, and never another note on its key.
    pub(crate) fn find_at(&mut self, now: u64, address: NoteAddress) -> Option<OpenNote<T>> {
        self.purge(now);
        self.entries
            .iter()
            .rev()
            .find(|open| open.is_addressed_by(address))
            .copied()
    }

    /// Whether a note on the slot with the key was taken by a steal and awaits its release.
    pub(crate) fn taken(
        &self,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> bool {
        self.taken_at(NoteAddress::keyed(slot, key))
    }

    /// Whether the note `address` names was taken by a steal and awaits its release.
    pub(crate) fn taken_at(&self, address: NoteAddress) -> bool {
        self.stolen.iter().any(|open| open.is_addressed_by(address))
    }

    /// The notes open and unreleased, oldest first.
    pub(crate) fn entries(&self) -> Vec<OpenNote<T>> {
        self.entries
            .iter()
            .copied()
            .filter(|open| open.ends.is_none())
            .collect()
    }

    /// Record a note the policy refused, so a later release of it still pairs. Pass one's,
    /// which leaves refusing to the minter.
    pub(crate) fn record(
        &mut self,
        now: u64,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
        tag: T,
    ) {
        self.record_at(now, NoteAddress::keyed(slot, key), tag);
    }

    /// Record a refused note without erasing its exact occurrence address.
    pub(crate) fn record_at(&mut self, now: u64, address: NoteAddress, tag: T) {
        let NoteAddress {
            slot,
            key,
            reference,
        } = address;
        self.entries.push(OpenNote {
            slot,
            key,
            reference,
            tag,
            delay: crate::time::FrameCount::ZERO,
            opened: now,
            starts: now,
            ends: None,
        });
    }

    /// How the steal that took `victim` for a note on `slot` and `key` is performed.
    ///
    /// Only `SameNote` retriggers, and only a taken note on the same node and key: under
    /// `Oldest` a taken note that happens to share the key still fades, because the policy
    /// names the oldest voice and says nothing about keys.
    pub(crate) fn steal_shape(
        &self,
        victim: &OpenNote<T>,
        slot: crate::plan::NoteSlot,
        key: crate::quantities::MidiNote,
    ) -> StealShape {
        match self.policy {
            crate::ir::StealingPolicy::SameNote { fade } => {
                if victim.slot == slot && victim.key == key {
                    StealShape::Retrigger
                } else {
                    StealShape::FadeThenStart(fade)
                }
            }
            crate::ir::StealingPolicy::Oldest { fade } => StealShape::FadeThenStart(fade),
            crate::ir::StealingPolicy::None => {
                StealShape::FadeThenStart(crate::time::FrameCount::ZERO)
            }
        }
    }

    /// Record how far the newest entry's edges are displaced: it starts that much later.
    pub(crate) fn delay_newest(&mut self, delay: crate::time::FrameCount) {
        if let Some(newest) = self.entries.last_mut() {
            newest.delay = delay;
            newest.starts = newest.opened.saturating_add(delay.as_u64());
        }
    }

    /// Give the newest entry its tag, once the minter has issued it.
    pub(crate) fn retag_newest(&mut self, tag: T) {
        if let Some(newest) = self.entries.last_mut() {
            newest.tag = tag;
        }
    }
}

pub(super) fn stamp_all<M: StampMinter>(
    minter: &mut M,
    plan: &CompiledPlan,
    epoch: StreamEpoch,
    events: &[CompiledEvent],
) -> Result<Stamped, SchedulePrepareError> {
    let expected = plan.id();
    let (compiled_producer, capacity) = compiled_capacity(plan);
    let policy = plan.stealing();

    // Pass one: everything that can refuse, before a mint. A foreign **parameter** slot is
    // deliberately not refused here: the renderer filters and counts it, which is the
    // documented post-swap behaviour ADR-0043 wants and which `lowering` asserts.
    let mut sounding: OriginalOpenNotes<()> = OriginalOpenNotes::new(capacity, policy);
    for (event_index, event) in events.iter().copied().enumerate() {
        match event.payload() {
            CompiledPayload::SetParameter { .. } | CompiledPayload::Controller(_) => {}
            CompiledPayload::NoteOn { slot, key, .. } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                if compiled_producer.is_none() {
                    return Err(SchedulePrepareError::NoCompiledNoteProducer { event_index });
                }
                // A refusal here is the minter's to report, in pass two, with its own cause —
                // over-emission or an eroded range, which only the minter can tell apart — so
                // the note is recorded anyway and pairing goes on as it did.
                let now = event.time().as_u64();
                if sounding.open(now, slot, key, ()) == Opened::Refused {
                    sounding.record(now, slot, key, ());
                }
            }
            CompiledPayload::NoteOff { slot, key } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                if sounding.close(event.time().as_u64(), slot, key) == Closed::Unmatched {
                    return Err(SchedulePrepareError::UnmatchedRelease { event_index });
                }
            }
            CompiledPayload::Bend { slot, key, .. }
            | CompiledPayload::Expression { slot, key, .. } => {
                if slot.plan() != expected {
                    return Err(SchedulePrepareError::ForeignPlan {
                        event_index,
                        expected,
                        actual: slot.plan(),
                    });
                }
                let now = event.time().as_u64();
                if sounding.find(now, slot, key).is_none() && !sounding.taken(slot, key) {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            }
        }
    }

    commit(minter, plan, epoch, events)
}

pub(super) fn commit<M: StampMinter, E: StampSource>(
    minter: &mut M,
    plan: &CompiledPlan,
    epoch: StreamEpoch,
    events: &[E],
) -> Result<Stamped, SchedulePrepareError> {
    let (compiled_producer, capacity) = compiled_capacity(plan);
    let policy = plan.stealing();

    // Pass two: mint. **A release frees its index here**, which is what makes a producer's
    // declared range its *polyphony* rather than the note count of a whole piece. The
    // renderer does not see this: it keeps its own registry, written by the events in the
    // order it applies them, so an index reissued below is still resolvable at both of the
    // occurrences that used it.
    let mut open: OriginalOpenNotes<crate::identity::NoteIdentity> =
        OriginalOpenNotes::new(capacity, policy);
    let mut stamped = Vec::with_capacity(events.len());
    let mut released_after_steal = 0_usize;
    let mut expressions_after_steal = 0_usize;
    let mut stole = false;
    // A released note's index is freed in the minter when its **displaced** release lands,
    // not when the release is placed: a stolen-in note ends `fade` frames after its authored
    // release, and freeing the index early let a later note-on mint onto a voice whose
    // deferred start then clobbered it. An independent read found it.
    let mut deferred: Vec<(u64, crate::identity::NoteIdentity)> = Vec::new();
    let stamp = |time: SampleTime, payload: EventPayload| {
        TimedEvent::new(
            EventEnvelope::new(epoch, time, TimeSource::Compiled),
            payload,
        )
    };
    for (event_index, event) in events.iter().copied().enumerate() {
        let time = event.stamp_time();
        let now = time.as_u64();
        deferred.retain(|(ends, identity)| {
            if *ends <= now {
                minter.release(*identity);
                false
            } else {
                true
            }
        });
        match event.stamp_payload() {
            StampPayload::CrossingGate(restore) => {
                stamped.push(stamp(time, EventPayload::ScopedRestore(restore)))
            }
            StampPayload::Controller(change) => {
                stamped.push(stamp(time, EventPayload::Controller(change)))
            }
            StampPayload::SetParameter { slot, value } => {
                stamped.push(stamp(time, EventPayload::SetParameter { slot, value }));
            }
            StampPayload::NoteOn {
                note,
                velocity,
                articulation,
            } => {
                let NoteAddress { slot, key, .. } = note;
                let Some(producer) = compiled_producer else {
                    return Err(SchedulePrepareError::NoCompiledNoteProducer { event_index });
                };
                let mint = |minter: &mut M| {
                    minter.mint_keyed(producer, slot, key).map_err(|source| {
                        SchedulePrepareError::Identity {
                            event_index,
                            source,
                        }
                    })
                };
                // The book decides; the minter is told. Placed **before** the mint so the
                // taken index is the free one the mint takes: with every index held it is
                // the only one, which is what puts the new note on the taken voice.
                let placeholder = crate::identity::NoteIdentity::placeholder(minter.table_id());
                match open.open_at(now, note, placeholder) {
                    Opened::Refused | Opened::Admitted => {
                        // `Refused` is the minter's over-emission, reported with its cause.
                        let identity = mint(minter)?;
                        open.retag_newest(identity);
                        stamped.push(stamp(
                            time,
                            EventPayload::Note {
                                identity,
                                edge: NoteEdge::On {
                                    slot,
                                    key,
                                    velocity,
                                    articulation,
                                },
                            },
                        ));
                    }
                    Opened::Stole(victim) => {
                        stole = true;
                        minter.release(victim.tag);
                        let identity = mint(minter)?;
                        open.retag_newest(identity);
                        let shape = open.steal_shape(&victim, slot, key);
                        let retrigger = shape == StealShape::Retrigger;
                        let fade = match shape {
                            StealShape::Retrigger => crate::time::FrameCount::ZERO,
                            StealShape::FadeThenStart(fade) => fade,
                        };
                        if retrigger || fade == crate::time::FrameCount::ZERO {
                            // ADR-0058 clause 4's `SameNote` retrigger — and a zero fade,
                            // which is the same shape: the held note ends and the new one
                            // starts at one position, an edge down and an edge up at one
                            // frame, so the envelope attacks from where it stood.
                            if retrigger {
                                stamped.push(stamp(
                                    time,
                                    EventPayload::Note {
                                        identity: victim.tag,
                                        edge: NoteEdge::Off,
                                    },
                                ));
                            } else {
                                stamped.push(stamp(
                                    time,
                                    EventPayload::Fade {
                                        identity: victim.tag,
                                        frames: fade,
                                    },
                                ));
                                stamped.push(stamp(time, EventPayload::Reset { identity }));
                            }
                            stamped.push(stamp(
                                time,
                                EventPayload::Note {
                                    identity,
                                    edge: NoteEdge::On {
                                        slot,
                                        key,
                                        velocity,
                                        articulation,
                                    },
                                },
                            ));
                        } else {
                            let starts = time.checked_add(fade).map_err(|_| {
                                SchedulePrepareError::StealUnrepresentable { event_index }
                            })?;
                            // The note's release is displaced with it (see `OpenNote::delay`).
                            open.delay_newest(fade);
                            stamped.push(stamp(
                                time,
                                EventPayload::Fade {
                                    identity: victim.tag,
                                    frames: fade,
                                },
                            ));
                            stamped.push(stamp(starts, EventPayload::Reset { identity }));
                            stamped.push(stamp(
                                starts,
                                EventPayload::Note {
                                    identity,
                                    edge: NoteEdge::On {
                                        slot,
                                        key,
                                        velocity,
                                        articulation,
                                    },
                                },
                            ));
                        }
                    }
                }
            }
            StampPayload::NoteOff { note } => match open.close_at(now, note) {
                Closed::Paired(note) => {
                    let ends = time
                        .checked_add(note.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    deferred.push((ends.as_u64(), note.tag));
                    stamped.push(stamp(
                        ends,
                        EventPayload::Note {
                            identity: note.tag,
                            edge: NoteEdge::Off,
                        },
                    ));
                }
                // ADR-0058 clause 5: the note this release names was ended by a steal, so
                // the release is dropped here — a named transformation, counted — rather
                // than reaching the loop as an orphan.
                Closed::DroppedAfterSteal(_) => {
                    released_after_steal = released_after_steal.saturating_add(1);
                }
                // Pass one proved this pairing exists — for the exact family, admission's
                // walk of this same body did — so the branch is unreachable rather than
                // tolerated, and it is written as a refusal anyway, because a silent
                // `continue` would drop an event ADR-0001 clause 16 forbids dropping.
                Closed::Unmatched => {
                    return Err(SchedulePrepareError::UnmatchedRelease { event_index });
                }
            },
            // `SOUND-INV-021`'s bend, resolved to the occurrence as a release is and displaced
            // with a note that took a voice, so it never precedes the start it moves. A bend
            // for a note a steal ended is dropped and counted with that note's release.
            StampPayload::Bend { note, cents } => match open.find_at(now, note) {
                Some(found) => {
                    let at = time
                        .checked_add(found.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    stamped.push(stamp(
                        at,
                        EventPayload::Bend {
                            identity: found.tag,
                            cents,
                        },
                    ));
                }
                None if open.taken_at(note) => {
                    expressions_after_steal = expressions_after_steal.saturating_add(1);
                }
                None => {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            },
            StampPayload::Expression { note, expression } => match open.find_at(now, note) {
                Some(found) => {
                    let at = time
                        .checked_add(found.delay)
                        .map_err(|_| SchedulePrepareError::StealUnrepresentable { event_index })?;
                    stamped.push(stamp(
                        at,
                        EventPayload::Expression {
                            identity: found.tag,
                            expression,
                        },
                    ));
                }
                None if open.taken_at(note) => {
                    expressions_after_steal = expressions_after_steal.saturating_add(1);
                }
                None => {
                    return Err(SchedulePrepareError::UnmatchedExpression { event_index });
                }
            },
        }
    }

    if stole {
        // A steal's expansion lands `fade` frames after its note-on, past later source
        // events; the list is put back in time order, stably, so equal-time events keep the
        // order they were stamped in — a reset before the note it makes room for.
        stamped.sort_by_key(|event| event.envelope().time());
        // ADR-0058 clause 7: the expansion is charged where the source events were, against
        // the compiled share, so a steal cannot put more into a quantum than the share admits.
        let positions: Vec<PlanPosition> = stamped
            .iter()
            .map(|event| PlanPosition::new(event.envelope().time().as_u64()))
            .collect();
        admit_linear(&positions, plan.compiled_event_share())
            .map_err(|source| SchedulePrepareError::StealsOverrunShare { source })?;
    }

    for (_, identity) in deferred {
        minter.release(identity);
    }

    // What the list never paired is exactly what this schedule still reserves in the
    // allocator: every paired release has freed its index by now, at its displaced time.
    // ADR-0050 clause 3 has the control release this set into the working copy it stamps a
    // replacement against, so the outgoing schedule and the candidate never compete.
    let outstanding = open.entries().iter().map(|note| note.tag).collect();
    Ok(Stamped {
        events: stamped,
        outstanding,
        released_after_steal,
        expressions_after_steal,
    })
}

fn first_window_over(sorted: &[u64], share: EventCount) -> Option<(u64, usize)> {
    let quantum = u64::from(QUANTUM_FRAMES);
    let mut end = 0_usize;
    for (start, first) in sorted.iter().copied().enumerate() {
        if end < start {
            end = start;
        }
        while end < sorted.len() && sorted[end].saturating_sub(first) < quantum {
            end += 1;
        }
        let count = end - start;
        if u32::try_from(count).unwrap_or(u32::MAX) <= share.get() {
            continue;
        }
        // The `share + 1`-th event in this window: the one whose presence makes it
        // over-full, and the one the earliest window has to reach.
        let Some(decisive) = share
            .as_usize()
            .and_then(|share| start.checked_add(share))
            .and_then(|index| sorted.get(index))
            .copied()
        else {
            // `count > share` means the index exists; a platform that cannot name it is
            // reported at the event-aligned start rather than answered with a guess.
            return Some((first, count));
        };
        let window_start = decisive.saturating_sub(quantum - 1);
        let mut held = 0_usize;
        for position in &sorted[start..] {
            if position.saturating_sub(window_start) >= quantum {
                break;
            }
            held += 1;
        }
        return Some((window_start, held));
    }
    None
}

fn check_window(frames: &[u64], share: EventCount) -> Result<(), AdmissionError> {
    let Some((window_start, count)) = first_window_over(frames, share) else {
        return Ok(());
    };
    Err(AdmissionError::WindowOverShare {
        window_start: PlanPosition::new(window_start),
        requested: EventCount::measured(u32::try_from(count).unwrap_or(u32::MAX)),
        share,
        quantum: QUANTUM_FRAMES,
    })
}

pub(super) fn admit_linear(
    positions: &[PlanPosition],
    share: EventCount,
) -> Result<(), AdmissionError> {
    let frames: Vec<u64> = positions.iter().map(|position| position.as_u64()).collect();
    check_window(&frames, share)
}

pub(super) fn admit_loop(
    positions: &[PlanPosition],
    start: PlanPosition,
    end: PlanPosition,
    share: EventCount,
) -> Result<(), AdmissionError> {
    if end <= start {
        return Err(AdmissionError::EmptyLoop { start, end });
    }
    let length = end.as_u64() - start.as_u64();
    let quantum = u64::from(QUANTUM_FRAMES);

    // The copies that can intersect one `Q`-frame window: those wholly inside it, plus the
    // one straddling each end. Clause 4's `ceil(Q / loop_length) + 2`.
    let copies = quantum.div_ceil(length).saturating_add(2);

    let inside: Vec<u64> = positions
        .iter()
        .map(|position| position.as_u64())
        .filter(|frame| *frame >= start.as_u64() && *frame < end.as_u64())
        .collect();
    if inside.is_empty() {
        return Ok(());
    }

    let mut extended: Vec<u64> = Vec::with_capacity(inside.len().saturating_mul(copies as usize));
    for copy in 0..copies {
        let Some(offset) = length.checked_mul(copy) else {
            return Err(AdmissionError::ExtensionUnrepresentable { start, end });
        };
        for frame in &inside {
            let Some(shifted) = frame.checked_add(offset) else {
                return Err(AdmissionError::ExtensionUnrepresentable { start, end });
            };
            extended.push(shifted);
        }
    }
    extended.sort_unstable();

    let Some((window_start, count)) = first_window_over(&extended, share) else {
        return Ok(());
    };
    // **The phase, and deliberately not the position.** The extension shares the plan's
    // origin — a copy sits at `frame + length * copy` — so this residue is a real anchor
    // phase on the plan's own axis. It is a witness rather than *the* phase: the same
    // overrun recurs at every copy, at a phase shifted by `length` each time, so a loop
    // whose length is not a multiple of `Q` fails at several phases and this names the
    // first the scan reaches.
    Err(AdmissionError::LoopWindowOverShare {
        start,
        end,
        phase: AnchorPhase::of(PlanPosition::new(window_start)),
        requested: EventCount::measured(u32::try_from(count).unwrap_or(u32::MAX)),
        share,
    })
}
