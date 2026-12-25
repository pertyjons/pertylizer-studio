//! The reference ledger model.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RawShadow {
    pub(super) occupied: usize,
    pub(super) queued_onsets: usize,
    pub(super) queued_ordinary: usize,
    pub(super) release_reservations: usize,
    pub(super) capacity: InputCapacity,
}

impl RawShadow {
    fn new(capacity: InputCapacity) -> Self {
        Self {
            occupied: 1,
            queued_onsets: 0,
            queued_ordinary: 0,
            release_reservations: 0,
            capacity,
        }
    }

    fn capacity_size(self) -> usize {
        usize::try_from(self.capacity.as_u32()).expect("fixture target represents input cells")
    }

    fn can_charge_onset(self) -> bool {
        self.occupied
            .checked_add(self.queued_onsets)
            .and_then(|count| count.checked_add(self.queued_ordinary))
            .and_then(|count| count.checked_add(self.release_reservations))
            .zip(self.capacity_size().checked_sub(4))
            .is_some_and(|(claimed, limit)| claimed <= limit)
    }

    fn can_charge_ordinary(self) -> bool {
        let Some(claimed) = self
            .occupied
            .checked_add(self.queued_onsets)
            .and_then(|count| count.checked_add(self.queued_ordinary))
            .and_then(|count| count.checked_add(self.release_reservations))
        else {
            return false;
        };
        let protected = if self.release_reservations > 0 { 3 } else { 2 };
        self.capacity_size()
            .checked_sub(protected)
            .is_some_and(|limit| claimed <= limit)
    }
}

/// Onset queue custody acquires four shared credits, its ring cell and one
/// future release cell. Consumers return only their own credits after their
/// outcomes; removing a source packet does not redeem its release reserve.
pub(super) struct Model {
    pub(super) rings: [VecDeque<RingPacket>; 2],
    pub(super) merge_frontiers: [Option<SampleTime>; 2],
    merge_last_submitted: [Option<SampleTime>; 2],
    pub(super) release_reservations: [usize; 2],
    pub(super) source_holds: Vec<SourceHold>,
    pub(super) retry_pending: [Option<PendingRetry>; 2],
    pub(super) release_pending: [Option<PendingRelease>; 2],
    pub(super) host_halted: bool,
    pub(super) terminal_fault: Option<(ModelSource, TerminalFault)>,
    pub(super) entries: Vec<Entry>,
    raw_binding: [Option<(ConnectionGeneration, u64)>; 2],
    raw_shadow: Option<[RawShadow; 2]>,
    pub(super) next: u64,
    pub(super) next_release: u64,
    pub(super) used: Counts,
    limits: Counts,
    ring_limit: usize,
}

impl Model {
    pub(super) fn new(limits: Counts, ring_limit: usize) -> Self {
        Self {
            rings: [VecDeque::new(), VecDeque::new()],
            merge_frontiers: [None; 2],
            merge_last_submitted: [None; 2],
            release_reservations: [0; 2],
            source_holds: Vec::new(),
            retry_pending: [None, None],
            release_pending: [None, None],
            host_halted: false,
            terminal_fault: None,
            entries: Vec::new(),
            raw_binding: [None, None],
            raw_shadow: None,
            next: 0,
            next_release: 0,
            used: Counts {
                tracker: 0,
                ingress: 0,
                results: 0,
                ledger: 0,
            },
            limits,
            ring_limit,
        }
    }

    pub(super) fn with_raw_capacity(mut self, capacity: InputCapacity) -> Self {
        self.raw_shadow = Some([RawShadow::new(capacity); 2]);
        self
    }

    pub(super) fn onset_preflight(&self, source: ModelSource) -> OnsetPreflight {
        let index = source.index();
        if self.host_halted {
            return OnsetPreflight::Halted;
        }
        if self.retry_pending[index].is_some() || self.release_pending[index].is_some() {
            return OnsetPreflight::Order;
        }
        if self.release_reservations[index] + 2 > self.ring_limit {
            return OnsetPreflight::NoCredit(NoCreditReason::SourceReserve);
        }
        if self
            .raw_shadow
            .is_some_and(|raw| !raw[index].can_charge_onset())
        {
            return OnsetPreflight::NoCredit(NoCreditReason::RawCapture);
        }
        for (used, limit, reason) in [
            (
                self.used.tracker,
                self.limits.tracker,
                NoCreditReason::Tracker,
            ),
            (
                self.used.ingress,
                self.limits.ingress,
                NoCreditReason::Ingress,
            ),
            (
                self.used.results,
                self.limits.results,
                NoCreditReason::Results,
            ),
            (self.used.ledger, self.limits.ledger, NoCreditReason::Ledger),
        ] {
            if used >= limit {
                return OnsetPreflight::NoCredit(reason);
            }
        }
        if self.next == u64::MAX {
            return OnsetPreflight::NoCredit(NoCreditReason::OccurrenceIdentity);
        }
        if self.rings[index].len() + self.release_reservations[index] + 2 > self.ring_limit {
            OnsetPreflight::Retry
        } else {
            OnsetPreflight::Ready
        }
    }

    pub(super) fn fault(
        &mut self,
        source: ModelSource,
        original: Midi1Input,
        reason: TerminalReason,
    ) {
        if self.host_halted {
            return;
        }
        self.terminal_fault = Some((source, TerminalFault { original, reason }));
        self.host_halted = true;
    }

    pub(super) fn submit(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
    ) -> Result<OccurrenceId, SubmitError> {
        self.submit_at(source, input, None)
    }

    pub(super) fn submit_at(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
        mapped_at: Option<SampleTime>,
    ) -> Result<OccurrenceId, SubmitError> {
        let Midi1Event::NoteOn { key, .. } = input.event() else {
            panic!("the reduced submit operation accepts only note onsets");
        };
        let index = source.index();
        if self.host_halted {
            return Err(SubmitError::Halted(input));
        }
        if mapped_at.is_some_and(|at| {
            self.merge_frontiers[index].is_some_and(|last| at < last)
                || self.merge_last_submitted[index].is_some_and(|last| at < last)
        }) {
            self.fault(source, input, TerminalReason::Order);
            return Err(SubmitError::Order(input));
        }
        let needs_retry = match self.onset_preflight(source) {
            OnsetPreflight::Halted => return Err(SubmitError::Halted(input)),
            OnsetPreflight::Order => {
                self.fault(source, input, TerminalReason::Order);
                return Err(SubmitError::Order(input));
            }
            OnsetPreflight::NoCredit(reason) => {
                self.fault(source, input, TerminalReason::NoCredit(reason));
                return Err(SubmitError::NoCredit(input, reason));
            }
            OnsetPreflight::Retry => true,
            OnsetPreflight::Ready => false,
        };
        let next = self.next + 1;
        self.next = next;
        if mapped_at.is_some() {
            self.merge_last_submitted[index] = mapped_at;
        }
        self.used.tracker += 1;
        self.used.ingress += 1;
        self.used.results += 1;
        self.used.ledger += 1;
        if let Some(raw) = self.raw_shadow.as_mut() {
            raw[index].queued_onsets += 1;
            raw[index].release_reservations += 1;
        }
        let attempt = Attempt {
            id: OccurrenceId(next),
            key: Key {
                source,
                channel: input.channel(),
                note: key,
            },
            input,
            mapped_at,
        };
        if needs_retry {
            let token = RetryToken {
                id: attempt.id,
                source,
            };
            self.retry_pending[index] = Some(PendingRetry {
                attempt,
                charge: limits(1),
            });
            return Err(SubmitError::Retry(token));
        }
        let id = attempt.id;
        self.source_holds.push(SourceHold {
            id,
            key: attempt.key,
            mapped_at: attempt.mapped_at,
            release_queued: false,
            retired: false,
        });
        self.release_reservations[index] += 1;
        self.rings[index].push_back(RingPacket::Onset(attempt));
        Ok(id)
    }

    pub(super) fn retry(&mut self, token: RetryToken) -> Result<OccurrenceId, RetryError> {
        let index = token.source.index();
        if self.retry_pending[index]
            .as_ref()
            .is_none_or(|pending| pending.attempt.id != token.id)
        {
            return Err(RetryError::Stale(token));
        }
        if self.host_halted {
            return Err(RetryError::Halted(token));
        }
        if self.rings[index].len() + self.release_reservations[index] + 2 > self.ring_limit {
            return Err(RetryError::Blocked(token));
        }
        let pending = self.retry_pending[index]
            .take()
            .expect("matching pending retry");
        let id = pending.attempt.id;
        self.source_holds.push(SourceHold {
            id,
            key: pending.attempt.key,
            mapped_at: pending.attempt.mapped_at,
            release_queued: false,
            retired: false,
        });
        self.release_reservations[index] += 1;
        self.rings[index].push_back(RingPacket::Onset(pending.attempt));
        Ok(id)
    }

    pub(super) fn retire(&mut self, token: RetryToken) -> Result<Retirement, RetryError> {
        let index = token.source.index();
        if self.retry_pending[index]
            .as_ref()
            .is_none_or(|pending| pending.attempt.id != token.id)
        {
            return Err(RetryError::Stale(token));
        }
        if self.host_halted {
            return Err(RetryError::Halted(token));
        }
        let pending = self.retry_pending[index]
            .take()
            .expect("matching pending retry");
        self.used.tracker -= pending.charge.tracker;
        self.used.ingress -= pending.charge.ingress;
        self.used.results -= pending.charge.results;
        if let Some(raw) = self.raw_shadow.as_mut() {
            raw[index].queued_onsets -= 1;
            raw[index].release_reservations -= 1;
        }
        self.source_holds.push(SourceHold {
            id: pending.attempt.id,
            key: pending.attempt.key,
            mapped_at: pending.attempt.mapped_at,
            release_queued: false,
            retired: true,
        });
        Ok(Retirement {
            id: pending.attempt.id,
            key: pending.attempt.key,
            input: pending.attempt.input,
            returned: Counts {
                tracker: pending.charge.tracker,
                ingress: pending.charge.ingress,
                results: pending.charge.results,
                ledger: 0,
            },
        })
    }

    pub(super) fn service(
        &mut self,
        source: ModelSource,
        raw: bool,
        ingress: bool,
    ) -> OccurrenceId {
        self.service_with_input(source, raw, ingress).0
    }

    /// An empty source can rule out later stamped onsets and releases before
    /// this time. Ordinary packets are outside this selector model.
    /// This models a serviced frontier, not one still in its source ring.
    pub(super) fn advance_merge_frontier(&mut self, source: ModelSource, at: SampleTime) -> bool {
        let index = source.index();
        if self.host_halted
            || !self.rings[index].is_empty()
            || self.retry_pending[index].is_some()
            || self.release_pending[index].is_some()
            || self.merge_frontiers[index].is_some_and(|last| at <= last)
            || self.merge_last_submitted[index].is_some_and(|last| at <= last)
        {
            return false;
        }
        self.merge_frontiers[index] = Some(at);
        true
    }

    /// Choose a stamped head only when no peer can still produce an earlier
    /// packet. Source index fixes ties; an empty peer needs a serviced frontier.
    pub(super) fn next_merged_stamped(&self) -> Option<(ModelSource, MergedHeadKind)> {
        if self.host_halted {
            return None;
        }
        let head = |source: ModelSource| match self.rings[source.index()].front()? {
            RingPacket::Onset(attempt) => attempt.mapped_at.map(|at| (at, MergedHeadKind::Onset)),
            RingPacket::Release { mapped_at, .. } => {
                mapped_at.map(|at| (at, MergedHeadKind::Release))
            }
            RingPacket::Ordinary => None,
        };
        let candidates = [ModelSource::First, ModelSource::Second];
        let candidate = candidates
            .into_iter()
            .filter_map(|source| head(source).map(|(at, kind)| (at, source, kind)))
            .min_by_key(|(at, source, _)| (*at, source.index()))?;
        let peer = candidates[1 - candidate.1.index()];
        if head(peer).is_some_and(|(at, _)| at >= candidate.0)
            || (self.rings[peer.index()].is_empty()
                && self.merge_frontiers[peer.index()].is_some_and(|at| at > candidate.0))
        {
            Some((candidate.1, candidate.2))
        } else {
            None
        }
    }

    pub(super) fn next_merged_onset(&self) -> Option<ModelSource> {
        match self.next_merged_stamped() {
            Some((source, MergedHeadKind::Onset)) => Some(source),
            Some((_, MergedHeadKind::Release)) | None => None,
        }
    }

    pub(super) fn service_next_merged_onset(
        &mut self,
        raw: bool,
        ingress: bool,
    ) -> Option<(ModelSource, OccurrenceId)> {
        let source = self.next_merged_onset()?;
        Some((source, self.service(source, raw, ingress)))
    }

    pub(super) fn service_next_merged_release(&mut self) -> Option<(ModelSource, ReleaseRoute)> {
        let (source, MergedHeadKind::Release) = self.next_merged_stamped()? else {
            return None;
        };
        Some((source, self.service_release(source)))
    }

    pub(super) fn service_with_input(
        &mut self,
        source: ModelSource,
        raw: bool,
        ingress: bool,
    ) -> (OccurrenceId, Key, Midi1Input) {
        assert!(!self.host_halted, "halted source service needs teardown");
        let RingPacket::Onset(attempt) = self.rings[source.index()]
            .pop_front()
            .expect("queued source occurrence")
        else {
            panic!("onset service cannot skip an earlier source packet");
        };
        if !raw {
            self.used.tracker -= 1;
            if let Some(shadow) = self.raw_shadow.as_mut() {
                shadow[source.index()].queued_onsets -= 1;
                shadow[source.index()].release_reservations -= 1;
            }
        }
        if !ingress {
            self.used.ingress -= 1;
        }
        self.entries.push(Entry {
            id: attempt.id,
            key: attempt.key,
            input: attempt.input,
            mapped_at: attempt.mapped_at,
            source_release: None,
            released: false,
            raw_held: raw,
            raw_onset: None,
            raw_release: None,
            ingress_held: ingress,
            ingress_disposition: if ingress {
                IngressDisposition::Pending
            } else {
                IngressDisposition::FakeRefused
            },
            ingress_command: None,
            ingress_occurrence: None,
            ingress_release_command: None,
            ingress_release_result: None,
            result_held: true,
        });
        (attempt.id, attempt.key, attempt.input)
    }

    pub(super) fn can_offer_ordinary(&self, source: ModelSource) -> bool {
        let index = source.index();
        !self.host_halted
            && self.retry_pending[index].is_none()
            && self.release_pending[index].is_none()
            && self.rings[index].len() + self.release_reservations[index] < self.ring_limit
            && self
                .raw_shadow
                .is_none_or(|raw| raw[index].can_charge_ordinary())
    }

    pub(super) fn offer_ordinary(&mut self, source: ModelSource) {
        assert!(self.can_offer_ordinary(source));
        let index = source.index();
        if let Some(raw) = self.raw_shadow.as_mut() {
            raw[index].queued_ordinary += 1;
        }
        self.rings[index].push_back(RingPacket::Ordinary);
    }

    pub(super) fn service_ordinary(&mut self, source: ModelSource) {
        assert!(!self.host_halted, "halted source service needs teardown");
        assert!(matches!(
            self.rings[source.index()].pop_front(),
            Some(RingPacket::Ordinary)
        ));
        if let Some(raw) = self.raw_shadow.as_mut() {
            let pressure = &mut raw[source.index()];
            assert!(pressure.queued_ordinary > 0);
            pressure.queued_ordinary -= 1;
            pressure.occupied += 1;
        }
    }

    pub(super) fn offer_release(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
    ) -> Result<ReleaseOffer, ReleaseOfferError> {
        self.offer_release_at(source, input, None)
    }

    pub(super) fn offer_release_at(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
        mapped_at: Option<SampleTime>,
    ) -> Result<ReleaseOffer, ReleaseOfferError> {
        assert!(matches!(input.event(), Midi1Event::KeyRelease { .. }));
        let index = source.index();
        if self.host_halted {
            return Err(ReleaseOfferError::Halted(input));
        }
        if mapped_at.is_some_and(|at| {
            self.merge_frontiers[index].is_some_and(|last| at < last)
                || self.merge_last_submitted[index].is_some_and(|last| at < last)
        }) {
            self.fault(source, input, TerminalReason::Order);
            return Err(ReleaseOfferError::Order(input));
        }
        if self.release_pending[index].is_some() {
            self.fault(source, input, TerminalReason::Order);
            return Err(ReleaseOfferError::Order(input));
        }
        if self.retry_pending[index].is_some() {
            let Some(next) = self.next_release.checked_add(1) else {
                self.fault(source, input, TerminalReason::ReleaseIdentity);
                return Err(ReleaseOfferError::IdentityExhausted(input));
            };
            self.next_release = next;
            self.release_pending[index] = Some(PendingRelease {
                id: ReleaseAttemptId(next),
                input,
                mapped_at,
            });
            if mapped_at.is_some() {
                self.merge_last_submitted[index] = mapped_at;
            }
            return Err(ReleaseOfferError::Blocked(ReleaseRetryToken {
                id: ReleaseAttemptId(next),
                source,
            }));
        }
        let result = self.enqueue_release(source, input, mapped_at);
        if result.is_ok() && mapped_at.is_some() {
            self.merge_last_submitted[index] = mapped_at;
        }
        result
    }

    pub(super) fn retry_release(
        &mut self,
        token: ReleaseRetryToken,
    ) -> Result<ReleaseOffer, ReleaseRetryError> {
        let index = token.source.index();
        if self.release_pending[index]
            .as_ref()
            .is_none_or(|pending| pending.id != token.id)
        {
            return Err(ReleaseRetryError::Stale(token));
        }
        if self.host_halted {
            return Err(ReleaseRetryError::Halted(token));
        }
        if self.retry_pending[index].is_some() {
            return Err(ReleaseRetryError::Blocked(token));
        }
        let pending = self.release_pending[index]
            .as_ref()
            .expect("matching pending release");
        let (input, mapped_at) = (pending.input, pending.mapped_at);
        let outcome = match self.enqueue_release(token.source, input, mapped_at) {
            Ok(outcome) => outcome,
            Err(ReleaseOfferError::Unmatched(original)) => ReleaseOffer::Unmatched(original),
            Err(ReleaseOfferError::MissingStamp(_)) => {
                self.release_pending[index] = None;
                return Err(ReleaseRetryError::MissingStamp(token));
            }
            Err(_) => return Err(ReleaseRetryError::Blocked(token)),
        };
        self.release_pending[index] = None;
        Ok(outcome)
    }

    fn enqueue_release(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
        mapped_at: Option<SampleTime>,
    ) -> Result<ReleaseOffer, ReleaseOfferError> {
        let Midi1Event::KeyRelease { key, .. } = input.event() else {
            panic!("the reduced release operation accepts only key releases");
        };
        let index = source.index();
        let key = Key {
            source,
            channel: input.channel(),
            note: key,
        };
        let hold_index = self
            .source_holds
            .iter()
            .position(|hold| hold.key == key && !hold.release_queued)
            .ok_or(ReleaseOfferError::Unmatched(input))?;
        if self.source_holds[hold_index].mapped_at.is_some() && mapped_at.is_none() {
            self.fault(source, input, TerminalReason::MissingReleaseStamp);
            return Err(ReleaseOfferError::MissingStamp(input));
        }
        let hold = &mut self.source_holds[hold_index];
        if hold.retired {
            let id = hold.id;
            self.source_holds.remove(hold_index);
            self.used.ledger -= 1;
            return Ok(ReleaseOffer::Retired(id));
        }
        assert!(self.release_reservations[index] > 0);
        assert!(self.rings[index].len() < self.ring_limit);
        hold.release_queued = true;
        self.release_reservations[index] -= 1;
        self.rings[index].push_back(RingPacket::Release {
            id: hold.id,
            key,
            input,
            mapped_at,
        });
        Ok(ReleaseOffer::Queued(hold.id))
    }

    pub(super) fn service_release(&mut self, source: ModelSource) -> ReleaseRoute {
        self.service_release_with_input(source).0
    }

    pub(super) fn service_release_with_input(
        &mut self,
        source: ModelSource,
    ) -> (ReleaseRoute, Key, Midi1Input) {
        assert!(!self.host_halted, "halted source service needs teardown");
        let Some(RingPacket::Release {
            id,
            key,
            input,
            mapped_at,
        }) = self.rings[source.index()].pop_front()
        else {
            panic!("release service cannot skip an earlier source packet");
        };
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.key == key && !entry.released)
            .expect("queued onset precedes its release");
        assert_eq!(entry.id, id, "release must preserve same-key FIFO");
        entry.released = true;
        entry.source_release = Some((input, mapped_at));
        let route = ReleaseRoute {
            id: entry.id,
            raw: entry.raw_held,
            ingress: entry.ingress_held,
        };
        let hold_index = self
            .source_holds
            .iter()
            .position(|hold| hold.id == id)
            .expect("release retains its source hold");
        self.source_holds.remove(hold_index);
        self.reap(route.id);
        (route, key, input)
    }

    pub(super) fn release(
        &mut self,
        source: ModelSource,
        input: Midi1Input,
    ) -> Option<ReleaseRoute> {
        match self.offer_release(source, input) {
            Ok(ReleaseOffer::Queued(_)) => Some(self.service_release(source)),
            Ok(ReleaseOffer::Retired(_)) => {
                panic!("direct release helper requires a queued onset")
            }
            Ok(ReleaseOffer::Unmatched(_)) => {
                panic!("direct release helper cannot consume a pending stray release")
            }
            Err(ReleaseOfferError::Unmatched(_)) => None,
            Err(
                ReleaseOfferError::Blocked(_)
                | ReleaseOfferError::Order(_)
                | ReleaseOfferError::Halted(_)
                | ReleaseOfferError::IdentityExhausted(_)
                | ReleaseOfferError::MissingStamp(_),
            ) => {
                panic!("direct release helper cannot skip pending source custody")
            }
        }
    }

    fn redeem_raw_release(&mut self, id: OccurrenceId) {
        let entry = self.entry_mut(id);
        assert!(entry.released && entry.raw_held);
        entry.raw_held = false;
        self.used.tracker -= 1;
        self.reap(id);
    }

    pub(super) fn settle_fake_raw_release(
        &mut self,
        id: OccurrenceId,
    ) -> Result<(), RawReceiptSettlementError> {
        let entry = self.entry_mut(id);
        if entry.raw_onset.is_some() {
            return Err(RawReceiptSettlementError::BoundToRealInput);
        }
        if !entry.released || !entry.raw_held {
            return Err(RawReceiptSettlementError::Unreleased);
        }
        self.redeem_raw_release(id);
        Ok(())
    }

    pub(super) fn bind_raw_onset(
        &mut self,
        id: OccurrenceId,
        raw_id: InputEventId,
    ) -> Result<(), RawOnsetBindError> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or(RawOnsetBindError::State)?;
        if !entry.raw_held || entry.raw_onset.is_some() {
            return Err(RawOnsetBindError::State);
        }
        if self
            .entries
            .iter()
            .any(|entry| entry.raw_onset == Some(raw_id))
        {
            return Err(RawOnsetBindError::Duplicate);
        }
        let source = entry.key.source.index();
        let generation = raw_id.generation();
        let serial = raw_id.serial();
        if let Some((bound_generation, last_serial)) = self.raw_binding[source] {
            if generation != bound_generation {
                return Err(RawOnsetBindError::SourceGeneration);
            }
            if serial <= last_serial {
                return Err(RawOnsetBindError::Duplicate);
            }
        } else if self.raw_binding[1 - source]
            .is_some_and(|(other_generation, _)| generation == other_generation)
        {
            return Err(RawOnsetBindError::SourceGeneration);
        }
        self.entry_mut(id).raw_onset = Some(raw_id);
        self.raw_binding[source] = Some((generation, serial));
        if let Some(raw) = self.raw_shadow.as_mut() {
            assert!(raw[source].queued_onsets > 0);
            raw[source].queued_onsets -= 1;
            raw[source].occupied += 1;
        }
        Ok(())
    }

    pub(super) fn admit_raw_release(&mut self, id: OccurrenceId, raw_id: InputEventId) {
        let entry = self.entry_mut(id);
        assert!(entry.released && entry.raw_held && entry.raw_release.is_none());
        let onset = entry.raw_onset.expect("raw onset must precede release");
        assert_eq!(raw_id.generation(), onset.generation());
        assert!(raw_id.serial() > onset.serial());
        let source = entry.key.source.index();
        entry.raw_release = Some(raw_id);
        if let Some(raw) = self.raw_shadow.as_mut() {
            assert!(raw[source].release_reservations > 0);
            raw[source].release_reservations -= 1;
            raw[source].occupied += 1;
        }
    }

    pub(super) fn admit_raw_frontier(&mut self, source: ModelSource) {
        if let Some(raw) = self.raw_shadow.as_mut() {
            raw[source.index()].occupied += 1;
        }
    }

    pub(super) fn collect_raw_receipts(&mut self, source: ModelSource, count: usize) {
        if let Some(raw) = self.raw_shadow.as_mut() {
            assert!(raw[source.index()].occupied >= count);
            raw[source.index()].occupied -= count;
        }
    }

    pub(super) fn raw_pressure(&self, source: ModelSource) -> RawShadow {
        self.raw_shadow.expect("raw-capacity fixture")[source.index()]
    }

    pub(super) fn settle_delivered_raw_release(
        &mut self,
        id: OccurrenceId,
        onset: &InputReceipt,
        release: &InputReceipt,
    ) -> Result<(), RawReceiptSettlementError> {
        let checked_raw = self.raw_shadow.is_some();
        let entry = self.entry_mut(id);
        if !entry.released || !entry.raw_held {
            return Err(RawReceiptSettlementError::Unreleased);
        }
        let raw_onset = entry
            .raw_onset
            .ok_or(RawReceiptSettlementError::UnboundOnset)?;
        if onset.id != raw_onset || onset.matched_onset.is_some() {
            return Err(RawReceiptSettlementError::WrongOnset);
        }
        if !matches!(
            onset.observation,
            InputObservation::Message { input, .. }
                if input.channel() == entry.key.channel
                    && matches!(input.event(), Midi1Event::NoteOn { key, .. } if key == entry.key.note)
        ) {
            return Err(RawReceiptSettlementError::WrongOnset);
        }
        if release.matched_onset != Some(raw_onset)
            || release.id.generation() != raw_onset.generation()
            || release.id.serial() <= raw_onset.serial()
            || (checked_raw && entry.raw_release != Some(release.id))
        {
            return Err(RawReceiptSettlementError::WrongRelease);
        }
        if !matches!(
            release.observation,
            InputObservation::Message { input, .. }
                if input.channel() == entry.key.channel
                    && matches!(input.event(), Midi1Event::KeyRelease { key, .. } if key == entry.key.note)
        ) {
            return Err(RawReceiptSettlementError::WrongRelease);
        }
        let occurrence = |receipt: &InputReceipt| match &receipt.outcome {
            InputOutcome::Delivered(SessionSourceOutcome::Published(record)) => record.occurrence,
            _ => None,
        };
        let onset_occurrence = occurrence(onset).ok_or(RawReceiptSettlementError::Undelivered)?;
        let release_occurrence =
            occurrence(release).ok_or(RawReceiptSettlementError::Undelivered)?;
        if onset_occurrence != release_occurrence {
            return Err(RawReceiptSettlementError::WrongOccurrence);
        }
        self.redeem_raw_release(id);
        Ok(())
    }

    pub(super) fn settle_ingress_release(
        &mut self,
        id: OccurrenceId,
    ) -> Result<(), IngressResultBindError> {
        if self.host_halted {
            return Err(IngressResultBindError::State);
        }
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return Err(IngressResultBindError::State);
        };
        if !entry.released
            || !entry.ingress_held
            || entry.ingress_command.is_some()
            || entry.ingress_release_command.is_some()
            || !matches!(
                (entry.ingress_disposition, entry.ingress_release_result),
                (
                    IngressDisposition::Accepted(accepted),
                    Some(Ok(MixedRetired {
                        occurrence,
                        cause: MixedRetireCause::Released(released),
                    })),
                ) if accepted == released && entry.ingress_occurrence == Some(occurrence)
            )
        {
            return Err(IngressResultBindError::State);
        }
        entry.ingress_held = false;
        self.used.ingress -= 1;
        self.reap(id);
        Ok(())
    }

    pub(super) fn settle_fake_ingress_release(&mut self, id: OccurrenceId) {
        assert!(!self.host_halted);
        let entry = self.entry_mut(id);
        assert!(
            entry.released
                && entry.ingress_held
                && entry.ingress_disposition == IngressDisposition::Pending
                && entry.mapped_at.is_none()
                && entry.ingress_command.is_none()
                && entry.ingress_release_command.is_none()
        );
        entry.ingress_held = false;
        self.used.ingress -= 1;
        self.reap(id);
    }

    pub(super) fn submit_ingress_onset(
        &mut self,
        control: &mut MixedOneShotControl,
        occurrence: OccurrenceId,
    ) -> Result<(MixedIngressCommandId, MixedIngressRequest), MixedOnsetSubmitError> {
        let entry = self.entry_mut(occurrence);
        assert!(
            entry.ingress_held
                && entry.ingress_disposition == IngressDisposition::Pending
                && entry.ingress_command.is_none()
        );
        let Midi1Event::NoteOn { key, velocity } = entry.input.event() else {
            panic!("source onset entry must retain an onset");
        };
        let at = entry
            .mapped_at
            .expect("source onset must retain mapped time");
        let (command, request) = control.submit_onset(
            MixedIngressOriginId(entry.id.0),
            super::super::TEST_SCOPE,
            at,
            key,
            velocity,
        )?;
        let MixedIngressRequest::Onset { occurrence, .. } = request else {
            panic!("an onset submit returns its onset request");
        };
        entry.ingress_command = Some((command, request));
        entry.ingress_occurrence = Some(occurrence);
        Ok((command, request))
    }

    pub(super) fn apply_ingress_onset_result(
        &mut self,
        occurrence: OccurrenceId,
        result: &MixedIngressResult,
    ) -> Result<(), IngressResultBindError> {
        let Some(index) = self.entries.iter().position(|entry| entry.id == occurrence) else {
            return Err(IngressResultBindError::State);
        };
        let entry = &self.entries[index];
        let Some((command, request)) = entry.ingress_command else {
            return Err(IngressResultBindError::State);
        };
        if !entry.ingress_held || entry.ingress_disposition != IngressDisposition::Pending {
            return Err(IngressResultBindError::State);
        }
        if result.id != command {
            return Err(IngressResultBindError::WrongCommand);
        }
        if result.request != request {
            return Err(IngressResultBindError::WrongRequest);
        }
        let MixedIngressOutcome::Onset(outcome) = result.outcome else {
            return Err(IngressResultBindError::WrongOutcome);
        };
        if let Ok(identity) = outcome
            && self
                .entries
                .iter()
                .any(|entry| entry.ingress_disposition == IngressDisposition::Accepted(identity))
        {
            return Err(IngressResultBindError::DuplicateIdentity);
        }
        let entry = &mut self.entries[index];
        entry.ingress_command = None;
        match outcome {
            Ok(identity) => entry.ingress_disposition = IngressDisposition::Accepted(identity),
            Err(reason) => {
                entry.ingress_disposition = IngressDisposition::Refused(reason);
                if !self.host_halted {
                    entry.ingress_held = false;
                    self.used.ingress -= 1;
                    self.reap(occurrence);
                }
            }
        }
        Ok(())
    }

    pub(super) fn submit_ingress_release(
        &mut self,
        control: &mut MixedOneShotControl,
        occurrence: OccurrenceId,
    ) -> Result<(MixedIngressCommandId, MixedIngressRequest), IngressReleaseSubmitError> {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == occurrence) else {
            return Err(IngressReleaseSubmitError::State);
        };
        if let Some(Err(reason)) = entry.ingress_release_result {
            return Err(IngressReleaseSubmitError::TerminalRefused(reason));
        }
        if self.host_halted {
            return Err(IngressReleaseSubmitError::State);
        }
        let IngressDisposition::Accepted(_) = entry.ingress_disposition else {
            return Err(IngressReleaseSubmitError::State);
        };
        let Some(occurrence) = entry.ingress_occurrence else {
            return Err(IngressReleaseSubmitError::State);
        };
        if !entry.released
            || !entry.ingress_held
            || entry.ingress_command.is_some()
            || entry.ingress_release_command.is_some()
            || entry.ingress_release_result.is_some()
        {
            return Err(IngressReleaseSubmitError::State);
        }
        let Some((_, Some(at))) = entry.source_release else {
            return Err(IngressReleaseSubmitError::State);
        };
        let (command, request) = control
            .submit_release(MixedIngressOriginId(entry.id.0), occurrence, at)
            .map_err(IngressReleaseSubmitError::Submit)?;
        entry.ingress_release_command = Some((command, request));
        Ok((command, request))
    }

    pub(super) fn apply_ingress_release_result(
        &mut self,
        occurrence: OccurrenceId,
        result: &MixedIngressResult,
    ) -> Result<(), IngressResultBindError> {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == occurrence) else {
            return Err(IngressResultBindError::State);
        };
        let Some((command, request)) = entry.ingress_release_command else {
            return Err(IngressResultBindError::State);
        };
        if result.id != command {
            return Err(IngressResultBindError::WrongCommand);
        }
        if result.request != request {
            return Err(IngressResultBindError::WrongRequest);
        }
        let MixedIngressOutcome::Release(outcome) = result.outcome else {
            return Err(IngressResultBindError::WrongOutcome);
        };
        entry.ingress_release_command = None;
        entry.ingress_release_result = Some(outcome);
        if let Err(reason) = outcome {
            let source = entry.key.source;
            let original = entry.source_release.expect("owned release input").0;
            self.fault(source, original, TerminalReason::IngressRelease(reason));
        }
        Ok(())
    }

    pub(super) fn collect_result(
        &mut self,
        id: OccurrenceId,
    ) -> Result<(), IngressResultBindError> {
        if self.host_halted {
            return Err(IngressResultBindError::State);
        }
        let entry = self.entry_mut(id);
        assert!(entry.result_held);
        entry.result_held = false;
        self.used.results -= 1;
        self.reap(id);
        Ok(())
    }

    pub(super) fn entry_mut(&mut self, id: OccurrenceId) -> &mut Entry {
        self.entries
            .iter_mut()
            .find(|entry| entry.id == id)
            .expect("source occurrence remains owned")
    }

    fn reap(&mut self, id: OccurrenceId) {
        if self.host_halted {
            return;
        }
        if let Some(index) = self.entries.iter().position(|entry| {
            entry.id == id
                && entry.released
                && !entry.raw_held
                && !entry.ingress_held
                && !entry.result_held
        }) {
            self.entries.remove(index);
            self.used.ledger -= 1;
        }
    }
}
