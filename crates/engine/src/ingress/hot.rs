//! The ingress store's audio-thread path: draining due entries into the publication.
//!
//! Like the other `hot.rs` files, this one may not allocate, lock, perform I/O, log, or
//! panic. It reads storage `prepare` already sized and moves one index.
//!
//! # Why stopping at the head is correct, and why it was not always
//!
//! An earlier version walked the whole occupied span and compacted what it did not charge,
//! because a producer offering a later stamp before an earlier one would otherwise have a
//! due entry held behind a future one. That is a real hazard, and it is now closed at the
//! **offer** instead: `PerformanceIngress` refuses a stamp behind one it has already
//! accepted, because non-monotone offers break identity reuse in a way no drain can repair
//! — a note-on reusing a freed index with an earlier stamp starts before the release it
//! followed.
//!
//! With stamps non-decreasing, reachability is monotone too: `row_of` maps a late stamp to
//! the window's first row and refuses only stamps past its end, so once an entry is out of
//! reach every entry behind it is as well. Stopping at the first unreachable entry is
//! therefore complete, and the drain moves one index rather than rewriting the ring.
//!
//! # Late is due, not skipped
//!
//! An entry whose destination is already behind the window start is **late**, and
//! `Publication::charge` gives it row zero under ADR-0043's preserving late clamp. Treating
//! it as not-yet-due instead is the defect that leaves it in the queue forever, because the
//! window only ever moves further away from it.

use super::PerformanceIngress;
use crate::publish::{ProducerClass, Publication, PublicationFault};
use crate::time::SampleTime;

impl PerformanceIngress {
    /// Charge every entry whose destination this call can reach, and keep the rest.
    ///
    /// `clock` is the render clock this call starts at. The drain records it even when it
    /// charges nothing, because the ordinary producing half does not own the render clock.
    /// `PerformanceIngress::admit` measures the forward horizon against this clock.
    ///
    /// **Each entry is charged to the class ADR-0046 clause 6 assigns it**, not to one class
    /// for the whole pass: a note-on spends the live share and its matching release redeems
    /// a hold into the guaranteed-release share. The pass's charges are therefore
    /// interleaved across two classes by design, and ADR-0023's producer-granular order is
    /// what makes that safe — the queue's own order is preserved, so a release can never
    /// precede the note-on it discharges.
    pub(crate) fn drain_into(
        &mut self,
        publication: &mut Publication<'_>,
        diagnostics: &mut crate::diagnostics::DiagnosticsReport,
        clock: SampleTime,
    ) -> Result<(), PublicationFault> {
        self.clock = clock;
        // `HOST-INV-009` requires the boundary's refusal counts to reach the structured
        // report, and the drain is the only place the two halves meet: they happened on the
        // producing half, before acceptance, where the report cannot be reached. Mirrored
        // first so a fault below still leaves them published — a stream that ended on a
        // contract violation is exactly when someone reads them.
        diagnostics.mirror_ingress_boundary(&self.counters);
        self.publish_pending(publication, false)?;
        // A bend can wait for a different lane's deferred onset. Walk the occupied
        // entries once, retaining future events in order even if a later offer is due.
        let mut read = self.expression_tail;
        let mut retained = 0;
        let mut write = read;
        let capacity = self.delayed_expressions.len();
        for _ in 0..self.expression_len {
            let event = self.delayed_expressions.get(read).copied().flatten();
            if let Some(event) = event
                && !publication.reaches(event)
            {
                if read != write {
                    if let Some(slot) = self.delayed_expressions.get_mut(read) {
                        *slot = None;
                    }
                    if let Some(slot) = self.delayed_expressions.get_mut(write) {
                        *slot = Some(event);
                    }
                }
                write = next(write, capacity);
                retained += 1;
            } else {
                if let Some(event) = event {
                    publication.charge(ProducerClass::Live, event)?;
                }
                if let Some(slot) = self.delayed_expressions.get_mut(read) {
                    *slot = None;
                }
            }
            read = next(read, capacity);
        }
        self.expression_len = retained;
        self.expression_head = write;

        self.publish_pending(publication, true)?;

        let capacity = self.entries.len();
        if capacity == 0 {
            return Ok(());
        }

        while self.len > 0 {
            let Some(entry) = self.entries.get(self.tail).copied().flatten() else {
                // Unreachable while `len` counts written slots. Stated as a skip rather
                // than an index, because the audio thread has no way to report a panic.
                self.tail = next(self.tail, capacity);
                self.len = self.len.saturating_sub(1);
                continue;
            };
            if !publication.reaches(entry.event) {
                break;
            }
            let class =
                if let crate::render::EventPayload::ReleaseGroup(group) = entry.event.payload() {
                    group.cause().class()
                } else if entry.redeems_hold {
                    ProducerClass::Release
                } else {
                    ProducerClass::Live
                };
            // **Charged before the entry is consumed.** A fault leaves the entry in place,
            // so the terminal response ends the stream without also silently losing the
            // event that caused it.
            publication.charge(class, entry.event)?;
            if let Some(slot) = self.entries.get_mut(self.tail) {
                *slot = None;
            }
            self.tail = next(self.tail, capacity);
            self.len = self.len.saturating_sub(1);
            // A drained credit-charged bend frees its budget place. The owner returns the
            // credit to the merger from the fall of this count.
        }

        // **No hold is discharged here.** The reservation keeps a queue slot free for a
        // release, and `offer_note_off` spends it the moment the release takes that slot.
        // Discharging again at publication would decrement it twice, which lets the queue
        // admit one entry too many for every note that has been in flight.
        Ok(())
    }
}

impl PerformanceIngress {
    /// Publish every deferred start the window reaches, and every displaced release.
    ///
    /// ADR-0058 at the live boundary: the start a steal deferred is a reset and a note-on
    /// `fade` frames after the offer, and its release is displaced likewise. They wait
    /// outside the ring because the ring's stamps are non-decreasing, and the drain publishes
    /// them as the same events the compiled path stamps. One slot per identity index, walked
    /// in full: bounded by the partition, allocating nothing.
    fn publish_pending(
        &mut self,
        publication: &mut Publication<'_>,
        releases: bool,
    ) -> Result<(), PublicationFault> {
        if self.pending_len == 0 {
            return Ok(());
        }
        for index in 0..self.pending.len() {
            let Some(Some(mut pending)) = self.pending.get(index).copied() else {
                continue;
            };
            let epoch = self.epoch;
            let source = self.time_source;
            let stamp = |time: SampleTime, payload: crate::render::EventPayload| {
                crate::render::TimedEvent::new(Self::envelope_for(epoch, time, source), payload)
            };
            if !pending.started {
                let reset = stamp(
                    pending.starts,
                    crate::render::EventPayload::Reset {
                        identity: pending.identity,
                    },
                );
                if !publication.reaches(reset) {
                    continue;
                }
                publication.charge(ProducerClass::Live, reset)?;
                publication.charge(
                    ProducerClass::Live,
                    stamp(
                        pending.starts,
                        crate::render::EventPayload::Note {
                            identity: pending.identity,
                            edge: crate::render::NoteEdge::On {
                                slot: pending.note,
                                key: pending.key,
                                velocity: pending.velocity,
                                articulation: pending.articulation,
                            },
                        },
                    ),
                )?;
                pending.started = true;
                // The record stays: the note's release, whenever it is offered, is displaced
                // by the fade and published from here, and until then the record says the
                // voice has started and may be taken.
                if let Some(slot) = self.pending.get_mut(index) {
                    *slot = Some(pending);
                }
            }
            if !releases {
                continue;
            }
            let Some(ends) = pending.ends else {
                continue;
            };
            if pending.off_published {
                continue;
            }
            let release = stamp(
                ends,
                crate::render::EventPayload::Note {
                    identity: pending.identity,
                    edge: crate::render::NoteEdge::Off,
                },
            );
            if !publication.reaches(release) {
                continue;
            }
            publication.charge(ProducerClass::Release, release)?;
            pending.off_published = true;
            if let Some(slot) = self.pending.get_mut(index) {
                // Kept until the producing half has freed the index in the minter, which
                // only it can do; `sweep` clears the slot then.
                if pending.table_released {
                    *slot = None;
                    self.pending_len = self.pending_len.saturating_sub(1);
                } else {
                    *slot = Some(pending);
                }
            }
        }
        Ok(())
    }
}

/// The next ring index, wrapping at the capacity.
const fn next(index: usize, capacity: usize) -> usize {
    let advanced = index.saturating_add(1);
    if advanced >= capacity { 0 } else { advanced }
}
