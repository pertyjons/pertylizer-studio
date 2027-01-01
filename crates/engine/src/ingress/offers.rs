//! Fixed-storage live admission; all preparation remains in the parent module.
use super::{
    ExhaustedResource, IngressEntry, IngressRefused, LiveOnset, PendingStart, PerformanceIngress,
};
use crate::{
    identity::{IdentityError, IdentityTable, NoteIdentity, Resolution},
    plan::ParameterSlot,
    quantities::{EventCount, ParameterValue},
    render::{EventEnvelope, EventPayload, NoteEdge, TimedEvent},
    time::{SampleTime, StreamEpoch, TimeSource},
};

impl PerformanceIngress {
    /// The crate-wide construction site for simulated provenance. Software
    /// Arrival arming never calls this factory for its own published events.
    pub(crate) const fn simulated_source() -> crate::time::TimeSource {
        crate::time::TimeSource::Simulated
    }

    /// Whether one new entry fits, together with `holds` further release reservations it
    /// would itself create.
    ///
    /// The invariant is `occupied + outstanding holds <= capacity`: every queued entry has
    /// a slot, and every hold has a slot kept for the release that will redeem it. A
    /// **note-on therefore needs two units** — its own entry and the reservation for the
    /// release it does not yet know about — which is why the count is a parameter rather
    /// than a constant. Asking for one unit for a note-on is the off-by-one that lets the
    /// last note-on into a queue with no room for its own release, and the promise this
    /// reservation exists to keep is exactly that release.
    ///
    /// A release asks nothing: it converts a reservation into an entry, so the sum does not
    /// move and the invariant carries it.
    fn room_for(&self, holds: usize) -> bool {
        self.room_for_entries(1, holds)
    }

    pub(crate) fn check_expression_room(&mut self, count: usize) -> Result<(), IngressRefused> {
        if self.room_for_entries(count, 0) {
            return Ok(());
        }
        self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
        Err(IngressRefused::Dropped {
            resource: ExhaustedResource::Slot,
        })
    }

    /// Room for `entries` more ring entries, with `holds` more reservations.
    ///
    /// A deferred start counts as the two live-class entries it will publish — a reset and a
    /// note-on; its release redeems the hold as any release does — so what waits outside the
    /// ring is charged as if it were inside it, and the density the ring's capacity bounds
    /// is unchanged by stealing.
    fn room_for_entries(&self, entries: usize, holds: usize) -> bool {
        let unstarted = self
            .pending
            .iter()
            .filter(|slot| slot.is_some_and(|record| !record.started))
            .count();
        let needed = self
            .len
            .saturating_add(self.expression_len)
            .saturating_add(unstarted.saturating_mul(2))
            .saturating_add(self.holds_outstanding.get() as usize)
            .saturating_add(entries)
            .saturating_add(holds)
            .saturating_add(usize::from(self.bend_withheld));
        needed <= self.entries.len()
    }

    /// Keeps one slot free of the next offers, so that a bend which must follow a note always
    /// has room once the note is taken.
    pub(crate) const fn withhold_bend(&mut self, withheld: bool) {
        self.bend_withheld = withheld;
    }

    /// Offer a parameter write.
    ///
    /// It takes a slot and nothing else: a control write opens no obligation, so ADR-0046's
    /// hold does not reach it.
    ///
    /// **Crate-private for the reason the note offers are**, although it needs no minter: the
    /// stream latches one store, and an offer that bypassed the latch would let a second
    /// store fill a queue the stream never adopted — and overwrite the first store's
    /// cumulative counters in the report, since the drain mirrors rather than accumulates.
    /// An independent review found the gap.
    pub(crate) fn offer_parameter(
        &mut self,
        time: SampleTime,
        slot: ParameterSlot,
        value: ParameterValue,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        if !self.room_for(0) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        self.enqueue_entry(time, EventPayload::SetParameter { slot, value }, false);
        Ok(())
    }

    /// Offer a validated controller replacement under the existing live queue's entitlement.
    pub(crate) fn offer_controller(
        &mut self,
        time: SampleTime,
        change: crate::controller::ControllerChange,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        if !self.room_for_entries(1, 0) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        self.enqueue_entry(time, EventPayload::Controller(change), false);
        Ok(())
    }

    /// Offer a note-on, acquiring its slot, hold and identity together.
    ///
    /// Returns the occurrence, because the caller needs it to release the note: the
    /// producer, not this store, decides which of its open notes an incoming note-off
    /// belongs to.
    ///
    /// **Crate-private, and reached through `StreamControl`.** The render contract's *stream
    /// has two owners* rule puts the identity **minter** on the off-thread half, which is
    /// `StreamControl`; a public method taking any `IdentityTable` would let a caller mint
    /// from a table the renderer never heard of, and the renderer would then refuse every
    /// edge as foreign. Routing the offer through the owner makes that unrepresentable
    /// rather than merely wrong.
    pub(crate) fn offer_note_on(
        &mut self,
        table: &mut IdentityTable,
        policy: crate::ir::StealingPolicy,
        onset: LiveOnset,
    ) -> Result<NoteIdentity, IngressRefused> {
        let LiveOnset {
            time,
            note,
            key,
            velocity,
            articulation,
        } = onset;
        self.admit(time)?;
        self.sweep(table, time);

        // The two cheap resources first, and both **before** the mint. A mint that
        // succeeded into a full queue would have to be undone, and undoing it is what
        // reissues an index whose generation has already advanced.
        if !self.room_for(1) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        if self.holds_outstanding >= self.hold_entitlement {
            // ADR-0058 at the boundary, where the holds run out with the voices: a producer
            // declaring as many holds as notes holds every reservation when every voice is
            // held. The taken note's release will not be queued — it is counted at this
            // boundary — so its hold goes with its voice to the note that takes it, and no
            // reservation is spent.
            if policy.steals() && table.note_grant_full(self.producer, note) {
                return self.steal(table, policy, onset, true);
            }
            self.counters.dropped_hold = self.counters.dropped_hold.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Hold,
            });
        }

        // Last, because it is the only one whose failure leaves state behind if it is not.
        // `IdentityTable::mint` commits nothing on failure, so a refusal here has taken
        // neither the slot nor the hold either.
        let identity = match table.mint_keyed(self.producer, note, key) {
            Ok(identity) => identity,
            Err(
                IdentityError::ProducerOverEmitted { .. } | IdentityError::GroupCapacity { .. },
            ) if policy.steals() => {
                // ADR-0058 at the live boundary: every index is held, so the policy
                // names the note to take. The victim is released in the minter and the mint
                // retried onto the index it freed — the only free one — and the note-on
                // expands as the compiled path's does: a retrigger of a held note on the same
                // node and key, or a fade from here and a start `fade` frames on, deferred.
                // A hold was still free, so the new note takes its own and the taken note's
                // stays outstanding until its release arrives.
                return self.steal(table, policy, onset, false);
            }
            Err(
                IdentityError::ProducerOverEmitted { .. }
                | IdentityError::ProducerRangeEroded { .. },
            ) => {
                self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
                return Err(IngressRefused::Dropped {
                    resource: ExhaustedResource::Identity,
                });
            }
            Err(_) => {
                // Missing instrument grants and invalid group targets take no identity,
                // entry or hold. Count every such refusal at the identity boundary;
                // a silent `Ok` would queue a note-on with no occurrence at all.
                self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
                return Err(IngressRefused::Dropped {
                    resource: ExhaustedResource::Identity,
                });
            }
        };

        self.holds_outstanding = self
            .holds_outstanding
            .checked_add(EventCount::measured(1))
            .unwrap_or(self.holds_outstanding);
        self.enqueue_entry(
            time,
            EventPayload::Note {
                identity,
                edge: NoteEdge::On {
                    slot: note,
                    key,
                    velocity,
                    articulation,
                },
            },
            false,
        );
        Ok(identity)
    }

    /// Take a voice for a note-on that found every admitted index held (ADR-0058).
    ///
    /// `transfer_hold`: the taken note's hold goes to the new note, because no hold was free.
    fn steal(
        &mut self,
        table: &mut IdentityTable,
        policy: crate::ir::StealingPolicy,
        onset: LiveOnset,
        transfer_hold: bool,
    ) -> Result<NoteIdentity, IngressRefused> {
        let LiveOnset { note, key, .. } = onset;
        // A voice waiting to start, or in the tail before its displaced release, is not
        // taken: its slot here is occupied. With none eligible the note-on is a shortage.
        // Eligible: no deferred record, or one that has started and is not in the tail
        // before a displaced release. A note that took a voice keeps its record until its
        // release is published, so its release is displaced by the fade whenever it arrives —
        // the compiled path's rule — and the record says whether the voice is committed.
        let pending = &self.pending;
        let eligible = |index: u16| match pending.get(usize::from(index)) {
            Some(None) => true,
            Some(Some(record)) => record.started && record.ends.is_none(),
            None => false,
        };
        let Some(victim) = table.victim(self.producer, policy, note, key, &eligible) else {
            self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Identity,
            });
        };
        // The replacement must use the victim's index. At the generation ceiling,
        // release retires that index instead of freeing it; refuse before ending the
        // victim or consuming its hold.
        if table.release_would_retire(victim) {
            self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Identity,
            });
        }
        let victim_note = table.note_of(victim);
        let retrigger = matches!(policy, crate::ir::StealingPolicy::SameNote { .. })
            && victim_note == Some(note)
            && self.stolen_key_matches(table, victim, key);
        let producer = self.producer;
        self.finish_steal(policy, onset, transfer_hold, victim, retrigger, || {
            if table.release(victim) != Resolution::Live {
                return None;
            }
            table.mint_keyed(producer, note, key).ok()
        })
    }

    fn finish_steal(
        &mut self,
        policy: crate::ir::StealingPolicy,
        onset: LiveOnset,
        transfer_hold: bool,
        victim: NoteIdentity,
        retrigger: bool,
        replace_victim_identity: impl FnOnce() -> Option<NoteIdentity>,
    ) -> Result<NoteIdentity, IngressRefused> {
        let LiveOnset {
            time,
            note,
            key,
            velocity,
            articulation,
        } = onset;
        // A retrigger publishes off/on. A fade publishes fade/reset/on, even when
        // the last two events wait outside the ring for their destination quantum.
        let entries = if retrigger { 2 } else { 3 };
        if !self.room_for_entries(entries, usize::from(!transfer_hold)) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        let fade = policy.fade().unwrap_or(crate::time::FrameCount::ZERO);
        let Ok(starts) = time.checked_add(if retrigger {
            crate::time::FrameCount::ZERO
        } else {
            fade
        }) else {
            self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Identity,
            });
        };
        let Some(identity) = replace_victim_identity() else {
            self.counters.dropped_identity = self.counters.dropped_identity.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Identity,
            });
        };
        // The taken note's own release is still to come; when it does it is counted, not
        // treated as an orphan, and it discharges the hold its note-on reserved.
        self.record_stolen(victim, transfer_hold);
        // The taken note's own deferred record, if it took this voice itself: its release is
        // now counted rather than displaced, so the record goes with the note. Any displaced
        // bend or expression queued for `victim` strictly after `time` (when `Fade` or `NoteOff`
        // terminates `victim` at the renderer) is retired so it cannot arrive as a runtime
        // orphan; updates due at or before `time` are preserved in order.
        if let Some(slot) = self.pending.get_mut(usize::from(victim.index()))
            && slot.is_some()
        {
            *slot = None;
            self.pending_len = self.pending_len.saturating_sub(1);
        }
        self.retire_delayed_after(victim, time);
        if !transfer_hold {
            self.holds_outstanding = self
                .holds_outstanding
                .checked_add(EventCount::measured(1))
                .unwrap_or(self.holds_outstanding);
        }
        if retrigger {
            self.enqueue_entry(
                time,
                EventPayload::Note {
                    identity: victim,
                    edge: NoteEdge::Off,
                },
                false,
            );
            self.enqueue_entry(
                time,
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::On {
                        slot: note,
                        key,
                        velocity,
                        articulation,
                    },
                },
                false,
            );
            return Ok(identity);
        }
        self.enqueue_entry(
            time,
            EventPayload::Fade {
                identity: victim,
                frames: fade,
            },
            false,
        );
        // A zero-frame fade shares its stamp with the attack. Keep all three events
        // in ring order, including any earlier onsets offered for this same sample.
        if fade == crate::time::FrameCount::ZERO {
            self.enqueue_entry(time, EventPayload::Reset { identity }, false);
            self.enqueue_entry(
                time,
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::On {
                        slot: note,
                        key,
                        velocity,
                        articulation,
                    },
                },
                false,
            );
            return Ok(identity);
        }
        if let Some(slot) = self.pending.get_mut(usize::from(identity.index())) {
            *slot = Some(PendingStart {
                delay: fade,
                identity,
                note,
                key,
                velocity,
                articulation,
                starts,
                started: false,
                ends: None,
                off_published: false,
                table_released: false,
            });
            self.pending_len = self.pending_len.saturating_add(1);
        }
        Ok(identity)
    }

    /// Drop any displaced bend or expression queued for `victim` strictly after `cutoff`.
    ///
    /// When `victim` is stolen at `cutoff`, the `Fade` or `NoteOff` written to the ring ends
    /// `victim` at `cutoff`. Delayed updates due at or before `cutoff` still land before the
    /// steal in publication order and are preserved; updates due strictly after `cutoff` would
    /// reach the renderer after `victim` is closed and become runtime orphans.
    fn retire_delayed_after(&mut self, victim: NoteIdentity, cutoff: SampleTime) {
        let capacity = self.delayed_expressions.len();
        if self.expression_len == 0 || capacity == 0 {
            return;
        }
        let mut read = self.expression_tail;
        let mut write = read;
        let mut retained = 0;
        for _ in 0..self.expression_len {
            let event = self.delayed_expressions.get(read).copied().flatten();
            let retire = event.is_some_and(|event| {
                event.envelope().time() > cutoff
                    && matches!(
                        event.payload(),
                        EventPayload::Bend { identity, .. }
                            | EventPayload::Expression { identity, .. }
                            if identity == victim
                    )
            });
            if retire {
                if let Some(slot) = self.delayed_expressions.get_mut(read) {
                    *slot = None;
                }
                self.counters.expressions_after_steal =
                    self.counters.expressions_after_steal.saturating_add(1);
            } else {
                if read != write {
                    if let Some(slot) = self.delayed_expressions.get_mut(read) {
                        *slot = None;
                    }
                    if let Some(slot) = self.delayed_expressions.get_mut(write) {
                        *slot = event;
                    }
                }
                write = if write + 1 == capacity { 0 } else { write + 1 };
                retained += 1;
            }
            read = if read + 1 == capacity { 0 } else { read + 1 };
        }
        self.expression_len = retained;
        self.expression_head = write;
    }

    /// Remember a taken note until its release arrives.
    fn record_stolen(&mut self, victim: NoteIdentity, transfer_hold: bool) {
        if !transfer_hold {
            for slot in &mut self.stolen_with_hold {
                if slot.is_none() {
                    *slot = Some(victim);
                    break;
                }
            }
            return;
        }
        for slot in &mut self.stolen_transferred {
            if slot.is_none() {
                *slot = Some(victim);
                return;
            }
        }
        let capacity = self.stolen_transferred.len();
        if capacity == 0 {
            return;
        }
        if let Some(slot) = self.stolen_transferred.get_mut(self.stolen_next) {
            *slot = Some(victim);
        }
        self.stolen_next = (self.stolen_next + 1) % capacity;
    }

    pub(crate) fn count_release_after_steal(&mut self) {
        self.counters.released_after_steal = self.counters.released_after_steal.saturating_add(1);
    }

    fn take_stolen(&mut self, identity: NoteIdentity) -> Option<bool> {
        for slot in &mut self.stolen_with_hold {
            if *slot == Some(identity) {
                *slot = None;
                return Some(true);
            }
        }
        for slot in &mut self.stolen_transferred {
            if *slot == Some(identity) {
                *slot = None;
                return Some(false);
            }
        }
        None
    }

    /// Free, in the minter, every deferred note whose displaced release has passed `now`, and
    /// forget those the drain has finished with. Run at each offer, where the minter is at
    /// hand: the drain cannot touch it.
    fn sweep(&mut self, table: &mut IdentityTable, now: SampleTime) {
        self.sweep_releases(now, |id| table.release(id));
    }
    fn sweep_releases(
        &mut self,
        now: SampleTime,
        mut release: impl FnMut(NoteIdentity) -> Resolution,
    ) {
        if self.pending_len == 0 {
            return;
        }
        for index in 0..self.pending.len() {
            let Some(Some(mut pending)) = self.pending.get(index).copied() else {
                continue;
            };
            let Some(ends) = pending.ends else {
                continue;
            };
            if ends > now {
                continue;
            }
            if !pending.table_released {
                let _ = release(pending.identity);
                pending.table_released = true;
            }
            if let Some(slot) = self.pending.get_mut(index) {
                if pending.off_published {
                    *slot = None;
                    self.pending_len = self.pending_len.saturating_sub(1);
                } else {
                    *slot = Some(pending);
                }
            }
        }
    }

    /// Whether the live note `victim` was minted at `key`.
    fn stolen_key_matches(
        &self,
        table: &IdentityTable,
        victim: NoteIdentity,
        key: crate::quantities::MidiNote,
    ) -> bool {
        table.key_of(victim) == Some(key)
    }

    /// Offer a per-note bend for a note this producer holds open (`SOUND-INV-021`).
    ///
    /// Offer a per-note pitch bend for an owned live identity, retaining every accepted bend.
    ///
    /// A bend opens no obligation, so it takes a slot and nothing else, as a parameter write
    /// does. One for a note whose start a steal deferred is displaced by the same fade — both
    /// before and after that start has been published — so its timing stays consistent with
    /// the displaced onset and release. One for a note that is not this producer's open live
    /// occurrence (including one already released into its fade tail) is refused as an orphan.
    pub(crate) fn is_pending_ended(&self, identity: NoteIdentity) -> bool {
        self.pending
            .get(usize::from(identity.index()))
            .copied()
            .flatten()
            .filter(|pending| pending.identity == identity)
            .is_some_and(|pending| pending.ends.is_some())
    }

    pub(crate) fn offer_bend(
        &mut self,
        table: &mut IdentityTable,
        time: SampleTime,
        identity: NoteIdentity,
        cents: crate::quantities::Cents,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        self.sweep(table, time);
        let pending = self
            .pending
            .get(usize::from(identity.index()))
            .copied()
            .flatten()
            .filter(|pending| pending.identity == identity);
        if identity.table() != table.id()
            || !self.owns(identity)
            || table.resolve(identity) != Resolution::Live
            || pending.is_some_and(|pending| pending.ends.is_some())
        {
            self.counters.orphan_expressions = self.counters.orphan_expressions.saturating_add(1);
            return Err(IngressRefused::OrphanExpression { identity });
        }
        if !self.room_for_entries(1, 0) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        let payload = EventPayload::Bend { identity, cents };
        if let Some(pending) = pending {
            let fade = pending.delay;
            // A displaced time the clock cannot hold is past every horizon.
            let Ok(at) = time.checked_add(fade) else {
                self.counters.beyond_horizon = self.counters.beyond_horizon.saturating_add(1);
                return Err(IngressRefused::BeyondHorizon {
                    time,
                    horizon_end: time,
                });
            };
            if let Some(entry) = self.delayed_expressions.get_mut(self.expression_head) {
                *entry = Some(crate::render::TimedEvent::new(
                    Self::envelope_for(self.epoch, at, self.time_source),
                    payload,
                ));
                self.expression_head = if self.expression_head + 1 == self.delayed_expressions.len()
                {
                    0
                } else {
                    self.expression_head + 1
                };
                self.expression_len = self.expression_len.saturating_add(1);
                self.last_accepted = Some(time);
                return Ok(());
            }
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        self.enqueue_entry(time, payload, false);
        Ok(())
    }

    /// Offer a source update for an owned live identity, retaining every accepted update.
    pub(crate) fn offer_expression(
        &mut self,
        table: &mut IdentityTable,
        time: SampleTime,
        identity: NoteIdentity,
        expression: crate::controller::NoteExpression,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        self.sweep(table, time);
        let pending = self
            .pending
            .get(usize::from(identity.index()))
            .copied()
            .flatten()
            .filter(|pending| pending.identity == identity);
        if identity.table() != table.id()
            || !self.owns(identity)
            || table.resolve(identity) != Resolution::Live
            || pending.is_some_and(|pending| pending.ends.is_some())
        {
            self.counters.orphan_expressions = self.counters.orphan_expressions.saturating_add(1);
            return Err(IngressRefused::OrphanExpression { identity });
        }
        if !self.room_for_entries(1, 0) {
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        let payload = EventPayload::Expression {
            identity,
            expression,
        };
        if let Some(pending) = pending {
            let fade = pending.delay;
            let Ok(at) = time.checked_add(fade) else {
                self.counters.beyond_horizon = self.counters.beyond_horizon.saturating_add(1);
                return Err(IngressRefused::BeyondHorizon {
                    time,
                    horizon_end: time,
                });
            };
            // The same capacity relation proved above covers both rings and every hold.
            if let Some(entry) = self.delayed_expressions.get_mut(self.expression_head) {
                *entry = Some(crate::render::TimedEvent::new(
                    Self::envelope_for(self.epoch, at, self.time_source),
                    payload,
                ));
                self.expression_head = if self.expression_head + 1 == self.delayed_expressions.len()
                {
                    0
                } else {
                    self.expression_head + 1
                };
                self.expression_len = self.expression_len.saturating_add(1);
                self.last_accepted = Some(time);
                return Ok(());
            }
            self.counters.dropped_slot = self.counters.dropped_slot.saturating_add(1);
            return Err(IngressRefused::Dropped {
                resource: ExhaustedResource::Slot,
            });
        }
        self.enqueue_entry(time, payload, false);
        Ok(())
    }

    /// Whether an identity's index lies in this producer's admitted range.
    pub(crate) fn owns(&self, identity: NoteIdentity) -> bool {
        self.pending.get(usize::from(identity.index())).is_some()
    }

    /// Offer the release of a note this producer opened.
    ///
    /// **It cannot be dropped for a full queue**, and that is ADR-0046 rather
    /// than a convenience: "Once the note-on is published, its matching release cannot be
    /// dropped by queue pressure." The hold acquired with the note-on is what reserves the
    /// room, so the release spends the hold and is written even when the queue is
    /// otherwise full — the queue is sized so that the notes a producer may hold open are
    /// exactly the releases it may owe.
    fn defer_release(
        &mut self,
        time: SampleTime,
        identity: NoteIdentity,
        resolution: Resolution,
    ) -> Option<Result<(), IngressRefused>> {
        let index = usize::from(identity.index());
        if let Some(Some(pending)) = self.pending.get_mut(index)
            && pending.identity == identity
            && pending.ends.is_none()
        {
            if resolution != Resolution::Live {
                self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
                return Some(Err(IngressRefused::OrphanRelease { identity }));
            }
            // The index is **not** freed here: the voice is committed until the displaced
            // release lands, and `sweep` frees it then.
            let fade = pending.delay;
            let Ok(ends) = time.checked_add(fade) else {
                self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
                return Some(Err(IngressRefused::OrphanRelease { identity }));
            };
            pending.ends = Some(ends);
            self.last_accepted = Some(time.max(self.last_accepted.unwrap_or(time)));
            self.holds_outstanding =
                EventCount::measured(self.holds_outstanding.get().saturating_sub(1));
            return Some(Ok(()));
        }
        None
    }

    pub(crate) fn offer_note_off(
        &mut self,
        table: &mut IdentityTable,
        time: SampleTime,
        identity: NoteIdentity,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        self.sweep(table, time);

        // A release naming nothing open is refused here rather than queued. Queuing it
        // would spend a slot to reach a renderer that refuses it one pass later, and the
        // producer would learn about it a callback too late to correct anything.
        //
        // `release` frees the minter's index as it resolves, which is what lets the next
        // note-on reuse it. The freed index comes back at the **next** generation, so the
        // occurrence still in flight stays distinguishable from the one that reuses its
        // index — and the renderer applies this release before that note-on, because both
        // are this producer's queue entries and ADR-0023 keeps a producer's own order.
        // **This producer's own occurrence, and this store's own hold.** Checking the table
        // alone accepted any live identity in it, including a *compiled* producer's: the
        // release then ended a note this producer never opened, spent this store's hold on
        // it, and left this producer's own note occupied — so the next note-on found the
        // range full with a hold still free. `release_for` refuses an index outside the
        // producer's admitted range. An independent review found it.
        //
        // The hold check below is the second half. Checking the table alone
        // accepts a release for a note some *other* store of the same producer opened: this
        // store would then saturate a zero hold count to zero and push without the room its
        // reservation was supposed to guarantee, while the store that minted the note kept a
        // hold nothing can ever discharge. ADR-0046 partitions entitlements so that
        // "no producer borrows another's unused holds", and an unowned release is exactly
        // that borrowing. An independent review found it.
        // ADR-0058: the release of a note a steal ended. Nothing to release — the
        // voice belongs to the note that took it — but the hold its note-on reserved is
        // discharged, and it is counted under its own name rather than as an orphan.
        if let Some(held_reservation) = self.take_stolen(identity) {
            self.count_release_after_steal();
            if held_reservation {
                self.holds_outstanding =
                    EventCount::measured(self.holds_outstanding.get().saturating_sub(1));
            }
            return Ok(());
        }
        if self.holds_outstanding == EventCount::NONE {
            self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
            return Err(IngressRefused::OrphanRelease { identity });
        }
        // A release for a note whose start the steal deferred is displaced with it, so the
        // note keeps its authored length and its release never precedes its start.
        if let Some(result) = self.defer_release(time, identity, table.resolve(identity)) {
            return result;
        }
        if table.release_for(self.producer, identity) != Resolution::Live {
            self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
            return Err(IngressRefused::OrphanRelease { identity });
        }

        // **The hold is discharged here, not at publication**, and the two are not
        // interchangeable: the reservation exists to keep a queue slot free for this
        // release, and the release now occupies one. Holding it until the drain would
        // reserve a slot for an event that is already sitting in a slot, which shrinks the
        // usable queue by one per note in flight.
        self.holds_outstanding =
            EventCount::measured(self.holds_outstanding.get().saturating_sub(1));
        self.enqueue_entry(
            time,
            EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            },
            true,
        );
        Ok(())
    }

    /// Release a note occurrence tracked by a live physical-key host (such as
    /// [`crate::host::live::LiveInputStream`]).
    ///
    /// Unlike [`Self::offer_note_off`], if an owned occurrence was stolen and its
    /// transferred-hold record was evicted from the bounded `stolen_transferred` ring
    /// after >= 4 subsequent steals, this discharges the release cleanly as a
    /// release-after-steal rather than terminating live playback with `OrphanRelease`.
    pub(crate) fn offer_held_note_off(
        &mut self,
        table: &mut IdentityTable,
        time: SampleTime,
        identity: NoteIdentity,
    ) -> Result<(), IngressRefused> {
        self.admit(time)?;
        self.sweep(table, time);
        if let Some(held_reservation) = self.take_stolen(identity) {
            self.count_release_after_steal();
            if held_reservation {
                self.holds_outstanding =
                    EventCount::measured(self.holds_outstanding.get().saturating_sub(1));
            }
            return Ok(());
        }
        if let Some(result) = self.defer_release(time, identity, table.resolve(identity)) {
            return result;
        }
        if table.resolve(identity) != Resolution::Live
            && identity.table() == table.id()
            && self.owns(identity)
        {
            // Not in `stolen_with_hold` (non-evicting) and not deferred, yet no longer live:
            // this held occurrence was stolen with its hold already transferred and later evicted
            // from `stolen_transferred`. Count it without failing the stream.
            self.count_release_after_steal();
            return Ok(());
        }
        if self.holds_outstanding == EventCount::NONE {
            self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
            return Err(IngressRefused::OrphanRelease { identity });
        }
        if table.release_for(self.producer, identity) != Resolution::Live {
            self.counters.orphan_releases = self.counters.orphan_releases.saturating_add(1);
            return Err(IngressRefused::OrphanRelease { identity });
        }
        self.holds_outstanding =
            EventCount::measured(self.holds_outstanding.get().saturating_sub(1));
        self.enqueue_entry(
            time,
            EventPayload::Note {
                identity,
                edge: NoteEdge::Off,
            },
            true,
        );
        Ok(())
    }

    /// The two checks every offer takes, whatever it carries.
    ///
    /// Monotonicity, and `HOST-INV-013`'s single evaluation of the forward horizon — see the
    /// module header for why this boundary is that site and the renderer's is retired.
    /// Nothing is checked against the stream's epoch: a store serves one epoch and
    /// re-preparation builds a new one, so a stamp from another stream cannot reach this.
    pub(super) fn admit(&mut self, time: SampleTime) -> Result<(), IngressRefused> {
        if let Some(last) = self.last_accepted
            && time < last
        {
            self.counters.non_monotone = self.counters.non_monotone.saturating_add(1);
            return Err(IngressRefused::NonMonotoneStamp { time, last });
        }
        // `HOST-INV-013`'s single evaluation. Measured from the render clock recorded
        // by the drain rather than from a caller's notion of now: this half does not own a clock, and a
        // horizon measured from an offer-side guess would move with the offerer.
        //
        // A store whose drain has not run yet measures from its origin, which is the
        // conservative direction — it admits less, never more.
        if let Ok(end) = self.clock.checked_add(self.forward_event_horizon)
            && time > end
        {
            self.counters.beyond_horizon = self.counters.beyond_horizon.saturating_add(1);
            return Err(IngressRefused::BeyondHorizon {
                time,
                horizon_end: end,
            });
        }
        Ok(())
    }

    /// Write one entry. Every caller has already decided it fits.
    /// The stamp every event this store publishes carries: its stream's epoch, the time the
    /// producer named, and the constructor-selected provenance. Arrival is unmeasured;
    /// the software route cannot assert a hardware timestamp.
    pub(crate) const fn envelope(&self, time: SampleTime) -> EventEnvelope {
        Self::envelope_for(self.epoch, time, self.time_source)
    }

    /// [`Self::envelope`] for a stream epoch, where the store itself is borrowed.
    pub(crate) const fn envelope_for(
        epoch: StreamEpoch,
        time: SampleTime,
        source: TimeSource,
    ) -> EventEnvelope {
        EventEnvelope::new(epoch, time, source)
    }

    pub(super) fn enqueue_entry(
        &mut self,
        time: SampleTime,
        payload: EventPayload,
        redeems_hold: bool,
    ) {
        let entry = IngressEntry {
            event: TimedEvent::new(self.envelope(time), payload),
            redeems_hold,
        };
        if let Some(slot) = self.entries.get_mut(self.head) {
            *slot = Some(entry);
        }
        self.last_accepted = Some(match self.last_accepted {
            Some(last) if last > time => last,
            _ => time,
        });
        self.head = self.head.saturating_add(1);
        if self.head >= self.entries.len() {
            self.head = 0;
        }
        self.len = self.len.saturating_add(1);
    }
}
