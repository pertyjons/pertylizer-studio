//! Fixed-custody audition admission and rendering; no owner is freed on this path.
use super::{
    AuditionId, AuditionOutcome, ConnectionGeneration, Entry, Held, LiveInputError,
    LiveInputStream, Midi1Input, MidiChannel, PreviewHeld, ReleaseCause,
};
use crate::{
    publish::ProducerClass,
    recording::notes::Midi1Event,
    render::{AudioBlockMut, EventPayload, TimedEvent},
    schedule::ScheduledRenderError,
    time::{FrameCount, QUANTUM_FRAMES, SampleTime},
};

impl LiveInputStream {
    pub fn holds(&self) -> crate::quantities::EventCount {
        self.ingress.holds_outstanding()
    }

    /// A note-on needs both a result entry and a held-occurrence cell. An
    /// earlier queued key release or sustain lift can free the latter only when
    /// its ordering and pedal state prove the cell available before this onset.
    /// Later queued events must preserve every pending onset's held-cell credit.
    /// The check uses prepared storage without allocation. Its worst-case scan
    /// is O(q² × (s + 1)) for quota q and source count s.
    pub fn queue(
        &mut self,
        id: AuditionId,
        nominal: SampleTime,
        input: Midi1Input,
    ) -> Result<(), LiveInputError> {
        self.queue_prepared(
            id,
            nominal,
            input,
            crate::articulation::PreparedVoiceArticulation::NONE,
            false,
            None,
        )
    }

    pub(super) fn queue_prepared(
        &mut self,
        id: AuditionId,
        nominal: SampleTime,
        input: Midi1Input,
        prepared_articulation: crate::articulation::PreparedVoiceArticulation,
        legato: bool,
        target_onset: Option<AuditionId>,
    ) -> Result<(), LiveInputError> {
        let port = self
            .sources
            .iter()
            .position(|source| source.generation == id.source)
            .ok_or(LiveInputError::Identity)?;
        if self.sources[port].serial >= id.serial {
            return Err(LiveInputError::Identity);
        }
        let index = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(LiveInputError::Capacity)?;
        if !self.closed
            && self
                .end
                .is_none_or(|(end, _)| nominal.max(self.clock()) < end)
        {
            // A collected result may free an entry while its key still owns a held cell.
            let occupied = self.held.iter().flatten().count();
            let pending = self
                .entries
                .iter()
                .flatten()
                .filter(|entry| {
                    entry.outcome.is_none()
                        && entry.staged.is_none()
                        && self
                            .end
                            .is_none_or(|(end, _)| entry.nominal.max(self.clock()) < end)
                        && matches!(entry.input.event(), Midi1Event::NoteOn { .. })
                })
                .count();
            if occupied >= self.held.len().saturating_sub(pending)
                && !self.can_stage_pending(
                    id,
                    nominal,
                    input,
                    prepared_articulation,
                    legato,
                    target_onset,
                )?
            {
                return Err(LiveInputError::Capacity);
            }
        }
        let cell = &mut self.entries[index];
        self.sources[port].serial = id.serial;
        *cell = Some(Entry {
            id,
            nominal,
            input,
            articulation: prepared_articulation,
            legato,
            target_onset,
            staged: None,
            outcome: self.closed.then_some(AuditionOutcome::Cancelled),
        });
        Ok(())
    }

    fn can_stage_pending(
        &mut self,
        id: AuditionId,
        nominal: SampleTime,
        input: Midi1Input,
        articulation: crate::articulation::PreparedVoiceArticulation,
        legato: bool,
        target_onset: Option<AuditionId>,
    ) -> Result<bool, LiveInputError> {
        self.preview.fill(None);
        // The queue can refuse a slide or a return, so any key that is down can come to hold
        // the voice. The preview counts them all, so that it never finds too much room.
        let recalls = matches!(
            self.articulation,
            crate::schedule::exact::notes::Articulation::Mono
                | crate::schedule::exact::notes::Articulation::Legato
        );
        for (preview, held) in self.preview.iter_mut().zip(&self.held) {
            *preview = held.map(|held| PreviewHeld {
                id: held.id,
                onset_order: held.onset_order,
                channel: held.channel,
                key: held.key,
                down: held.down,
                identity_possible: held.identity.is_some() || (recalls && held.down),
            });
        }
        let mut preview_seq = self.onset_seq;

        let source_rank = self
            .sources
            .iter()
            .position(|source| source.generation == id.source)
            .ok_or(LiveInputError::Identity)?;
        let candidate = Entry {
            id,
            nominal,
            input,
            articulation,
            legato,
            target_onset,
            staged: None,
            outcome: None,
        };
        let candidate_order = (nominal, source_rank, id.serial);
        let mut last = None;
        loop {
            let mut next = last
                .is_none_or(|prior| candidate_order > prior)
                .then_some((candidate_order, candidate));
            for entry in self.entries.iter().flatten() {
                if entry.outcome.is_some()
                    || entry.staged.is_some()
                    || self
                        .end
                        .is_some_and(|(end, _)| entry.nominal.max(self.clock()) >= end)
                {
                    continue;
                }
                let rank = self
                    .sources
                    .iter()
                    .position(|source| source.generation == entry.id.source)
                    .ok_or(LiveInputError::Identity)?;
                let order = (entry.nominal, rank, entry.id.serial);
                if last.is_some_and(|prior| order <= prior) {
                    continue;
                }
                if next.as_ref().is_none_or(|(prior, _)| order < *prior) {
                    next = Some((order, *entry));
                }
            }
            let Some((order, entry)) = next else {
                break;
            };
            match entry.input.event() {
                Midi1Event::NoteOn { key, .. } => {
                    let mut vacant = None;
                    for (index, cell) in self.preview.iter().enumerate() {
                        if cell.is_none() {
                            vacant = Some(index);
                            break;
                        }
                    }
                    let Some(index) = vacant else {
                        return Ok(false);
                    };
                    if self.articulation == crate::schedule::exact::notes::Articulation::Unison
                        && !entry.legato
                    {
                        for cell in self.preview.iter_mut().flatten() {
                            cell.identity_possible = false;
                        }
                    }
                    // For Polyphonic + per-note legato, keep predecessor `identity_possible`
                    // conservatively true so sustain-pedal cell-lifetime preview never
                    // under-counts occupied `held` cells if a predecessor voice already ended.
                    let onset_order = preview_seq;
                    preview_seq = preview_seq.wrapping_add(1);
                    self.preview[index] = Some(PreviewHeld {
                        id: entry.id,
                        onset_order,
                        channel: entry.input.channel(),
                        key,
                        down: true,
                        identity_possible: true,
                    });
                }
                Midi1Event::KeyRelease { key, .. } => {
                    let mut selected: Option<(usize, u64)> = None;
                    for (index, cell) in self.preview.iter().enumerate() {
                        if let Some(held) = cell
                            && held.down
                            && held.id.source == entry.id.source
                            && held.channel == entry.input.channel()
                            && held.key == key
                            && entry.target_onset.is_none_or(|target| held.id == target)
                            && selected.is_none_or(|(_, serial)| held.id.serial < serial)
                        {
                            selected = Some((index, held.id.serial));
                        }
                    }
                    if let Some((index, _)) = selected {
                        let port = order.1;
                        let channel = entry.input.channel();
                        let mut pedal_down = self.sources[port].pedal[channel.as_index()];
                        let mut last_pedal = None;
                        for pending in self.entries.iter().flatten() {
                            if pending.outcome.is_some()
                                || pending.staged.is_some()
                                || pending.id.source != entry.id.source
                                || pending.input.channel() != channel
                            {
                                continue;
                            }
                            let pending_order = (pending.nominal, port, pending.id.serial);
                            if pending_order < order
                                && last_pedal.is_none_or(|prior| pending_order > prior)
                                && let Midi1Event::Sustain { down } = pending.input.event()
                            {
                                pedal_down = down;
                                last_pedal = Some(pending_order);
                            }
                        }
                        if candidate.id.source == entry.id.source
                            && candidate.input.channel() == channel
                            && candidate_order < order
                            && last_pedal.is_none_or(|prior| candidate_order > prior)
                            && let Midi1Event::Sustain { down } = candidate.input.event()
                        {
                            pedal_down = down;
                        }
                        let mut released_active = false;
                        if let Some(held) = self.preview[index].as_mut() {
                            held.down = false;
                            if !held.identity_possible {
                                self.preview[index] = None;
                            } else if !pedal_down {
                                released_active = true;
                                self.preview[index] = None;
                            }
                        }
                        if released_active
                            && matches!(
                                self.articulation,
                                crate::schedule::exact::notes::Articulation::Mono
                                    | crate::schedule::exact::notes::Articulation::Legato
                            )
                        {
                            let mut recall: Option<(usize, u64)> = None;
                            for (pos, cell) in self.preview.iter().enumerate() {
                                if let Some(h) = cell
                                    && h.down
                                    && recall.is_none_or(|(_, ord)| h.onset_order > ord)
                                {
                                    recall = Some((pos, h.onset_order));
                                }
                            }
                            if let Some((r_idx, _)) = recall
                                && let Some(rec) = self.preview[r_idx].as_mut()
                            {
                                rec.identity_possible = true;
                            }
                        }
                    }
                }
                Midi1Event::Sustain { down: false } => {
                    let mut released_active = false;
                    for cell in &mut self.preview {
                        if let Some(held) = *cell
                            && held.id.source == entry.id.source
                            && held.channel == entry.input.channel()
                            && !held.down
                        {
                            if held.identity_possible {
                                released_active = true;
                            }
                            *cell = None;
                        }
                    }
                    if released_active
                        && matches!(
                            self.articulation,
                            crate::schedule::exact::notes::Articulation::Mono
                                | crate::schedule::exact::notes::Articulation::Legato
                        )
                    {
                        let mut any_active = false;
                        let mut recall: Option<(usize, u64)> = None;
                        for (pos, cell) in self.preview.iter().enumerate() {
                            if let Some(h) = cell {
                                if h.identity_possible {
                                    any_active = true;
                                }
                                if h.down && recall.is_none_or(|(_, ord)| h.onset_order > ord) {
                                    recall = Some((pos, h.onset_order));
                                }
                            }
                        }
                        if !any_active
                            && let Some((r_idx, _)) = recall
                            && let Some(rec) = self.preview[r_idx].as_mut()
                        {
                            rec.identity_possible = true;
                        }
                    }
                }
                Midi1Event::Sustain { down: true } | Midi1Event::PitchBend { .. } => {}
            }
            last = Some(order);
        }
        Ok(true)
    }

    /// The consumer must reconcile any raw capture annotation before returning this cell.
    pub fn take_outcome(&mut self, id: AuditionId) -> Option<AuditionOutcome> {
        for cell in &mut self.entries {
            if let Some(entry) = cell
                && entry.id == id
                && let Some(outcome) = entry.outcome
            {
                *cell = None;
                return Some(outcome);
            }
        }
        None
    }

    /// Called only for an applied ordered transport end, before rendering its span.
    pub fn end_at(&mut self, at: SampleTime, cause: ReleaseCause) -> Result<(), LiveInputError> {
        if at < self.clock() || !at.as_u64().is_multiple_of(u64::from(QUANTUM_FRAMES)) {
            return Err(LiveInputError::Shape);
        }
        // A compiled cut names no live occurrence, and a whole-owner reset belongs to the
        // mixed owner; the live store would refuse either later, inside a callback.
        if cause == ReleaseCause::CompiledPanic || cause == ReleaseCause::Reset {
            return Err(LiveInputError::Ingress(
                crate::ingress::IngressRefused::ReleaseGroup,
            ));
        }
        if self.end.is_none_or(|(prior, _)| at < prior) {
            self.end = Some((at, cause));
        }
        Ok(())
    }

    /// After callback join, unresolved operations become cancellations, never executions.
    pub fn interrupt(&mut self) {
        self.closed = true;
        self.failed = true;
        self.cancel_parameters();
        for entry in self.entries.iter_mut().flatten() {
            if entry.outcome.is_none() {
                entry.outcome = Some(AuditionOutcome::Cancelled);
            }
            entry.staged = None;
        }
    }

    fn latest_down_held(&self) -> Option<usize> {
        let mut recall: Option<(usize, u64)> = None;
        for (pos, h) in self.held.iter().enumerate() {
            if let Some(h) = h
                && h.down
                && !h.refused
                && recall.is_none_or(|(_, order)| h.onset_order > order)
            {
                recall = Some((pos, h.onset_order));
            }
        }
        recall.map(|(pos, _)| pos)
    }

    fn source_bend(
        &self,
        source: ConnectionGeneration,
        channel: MidiChannel,
    ) -> Result<crate::quantities::Cents, LiveInputError> {
        let port = self
            .sources
            .iter()
            .position(|s| s.generation == source)
            .ok_or(LiveInputError::Identity)?;
        Ok(self.sources[port].bend[channel.as_index()])
    }

    fn release(
        &mut self,
        at: SampleTime,
        scope: Option<(ConnectionGeneration, MidiChannel)>,
        cause: ReleaseCause,
    ) -> Result<(), LiveInputError> {
        if self.control.plan().stealing() != crate::ir::StealingPolicy::None {
            for cell in &mut self.held {
                if let Some(held) = cell
                    && selected(held, scope)
                {
                    if let Some(identity) = held.identity {
                        self.control
                            .offer_held_note_off(&mut self.ingress, at, identity)?;
                        held.identity = None;
                    }
                    if !held.down {
                        *cell = None;
                    }
                }
            }
            return Ok(());
        }
        // Chunk releases into RELEASE_GROUP_CAPACITY batches so >8 simultaneously held notes
        // release cleanly without heap allocation.
        let mut cursor = 0usize;
        while cursor < self.held.len() {
            let mut first = None;
            let mut scan = cursor;
            while scan < self.held.len() {
                if let Some(held) = self.held[scan]
                    && selected(&held, scope)
                    && held.identity.is_some()
                {
                    first = held.identity;
                    break;
                }
                scan += 1;
            }
            let Some(first) = first else {
                break;
            };
            let mut identities = [first; crate::ingress::RELEASE_GROUP_CAPACITY];
            let mut count = 0usize;
            while scan < self.held.len() && count < crate::ingress::RELEASE_GROUP_CAPACITY {
                if let Some(held) = self.held[scan]
                    && selected(&held, scope)
                    && let Some(identity) = held.identity
                {
                    identities[count] = identity;
                    count += 1;
                }
                scan += 1;
            }
            self.control
                .offer_release_group(&mut self.ingress, at, &identities[..count], cause)?;
            cursor = scan;
        }
        for cell in &mut self.held {
            if let Some(held) = cell
                && selected(held, scope)
            {
                held.identity = None;
                if !held.down {
                    *cell = None;
                }
            }
        }
        Ok(())
    }

    /// The outcome of sliding the voice of the held key at `pos` to a new one. When the
    /// slide was refused, the held key keeps the voice, and only the new note is lost.
    fn slide(
        &mut self,
        pos: usize,
        voice: crate::identity::NoteIdentity,
        bend: crate::quantities::Cents,
        offered: Result<(), crate::ingress::IngressRefused>,
    ) -> (
        Result<crate::identity::NoteIdentity, crate::ingress::IngressRefused>,
        Option<crate::quantities::Cents>,
    ) {
        match offered {
            Ok(()) => (Ok(voice), Some(bend)),
            Err(refusal) => {
                if let Some(cell) = self.held.get_mut(pos).and_then(Option::as_mut) {
                    cell.identity = Some(voice);
                    cell.transferred_legato = false;
                }
                (Err(refusal), None)
            }
        }
    }

    fn input(&mut self, entry: Entry, at: SampleTime) -> Result<AuditionOutcome, LiveInputError> {
        let port = self
            .sources
            .iter()
            .position(|source| source.generation == entry.id.source)
            .ok_or(LiveInputError::Identity)?;
        let channel = entry.input.channel();
        let channel_index = channel.as_index();
        let executed = AuditionOutcome::Executed {
            epoch: self.epoch(),
            at,
        };
        match entry.input.event() {
            Midi1Event::NoteOn { key, velocity } => {
                // Refused onsets retain a FIFO tombstone until their own key release.
                let index = self
                    .held
                    .iter()
                    .position(Option::is_none)
                    .ok_or(LiveInputError::Capacity)?;
                let (result, legato_prev_bend) = match self.articulation {
                    crate::schedule::exact::notes::Articulation::Mono
                    | crate::schedule::exact::notes::Articulation::Unison => {
                        if entry.legato {
                            let mut existing_idx = None;
                            for (pos, cell) in self.held.iter().enumerate() {
                                if let Some(held) = cell
                                    && held.identity.is_some()
                                {
                                    existing_idx = Some(pos);
                                    break;
                                }
                            }
                            if let Some(pos) = existing_idx
                                && let Some((active_id, prev_source, prev_channel)) =
                                    self.held[pos].as_mut().and_then(|cell| {
                                        let active_id = cell.identity.take()?;
                                        Some((active_id, cell.id.source, cell.channel))
                                    })
                            {
                                if self.control.is_note_live(&self.ingress, active_id) {
                                    if let Some(cell) = self.held[pos].as_mut() {
                                        cell.transferred_legato = true;
                                    }
                                    let prev_bend = self.source_bend(prev_source, prev_channel)?;
                                    let offered = self.control.offer_expression(
                                        &mut self.ingress,
                                        at,
                                        active_id,
                                        crate::controller::NoteExpression::Legato {
                                            key,
                                            velocity,
                                            articulation: entry.articulation,
                                        },
                                    );
                                    self.slide(pos, active_id, prev_bend, offered)
                                } else {
                                    self.control.offer_held_note_off(
                                        &mut self.ingress,
                                        at,
                                        active_id,
                                    )?;
                                    (
                                        self.control.offer_articulated_note_on(
                                            &mut self.ingress,
                                            at,
                                            self.note,
                                            key,
                                            velocity,
                                            entry.articulation,
                                        ),
                                        None,
                                    )
                                }
                            } else {
                                (
                                    self.control.offer_articulated_note_on(
                                        &mut self.ingress,
                                        at,
                                        self.note,
                                        key,
                                        velocity,
                                        entry.articulation,
                                    ),
                                    None,
                                )
                            }
                        } else {
                            for cell in self.held.iter_mut().flatten() {
                                if let Some(old_id) = cell.identity.take() {
                                    self.control.offer_held_note_off(
                                        &mut self.ingress,
                                        at,
                                        old_id,
                                    )?;
                                }
                            }
                            (
                                self.control.offer_articulated_note_on(
                                    &mut self.ingress,
                                    at,
                                    self.note,
                                    key,
                                    velocity,
                                    entry.articulation,
                                ),
                                None,
                            )
                        }
                    }
                    crate::schedule::exact::notes::Articulation::Legato => {
                        let mut existing_idx = None;
                        for (pos, cell) in self.held.iter().enumerate() {
                            if let Some(held) = cell
                                && held.identity.is_some()
                            {
                                existing_idx = Some(pos);
                                break;
                            }
                        }
                        if let Some(pos) = existing_idx
                            && let Some((active_id, prev_source, prev_channel)) =
                                self.held[pos].as_mut().and_then(|cell| {
                                    let active_id = cell.identity.take()?;
                                    Some((active_id, cell.id.source, cell.channel))
                                })
                        {
                            if self.control.is_note_live(&self.ingress, active_id) {
                                if let Some(cell) = self.held[pos].as_mut() {
                                    cell.transferred_legato = true;
                                }
                                let prev_bend = self.source_bend(prev_source, prev_channel)?;
                                let offered = self.control.offer_expression(
                                    &mut self.ingress,
                                    at,
                                    active_id,
                                    crate::controller::NoteExpression::Legato {
                                        key,
                                        velocity,
                                        articulation: entry.articulation,
                                    },
                                );
                                self.slide(pos, active_id, prev_bend, offered)
                            } else {
                                self.control.offer_held_note_off(
                                    &mut self.ingress,
                                    at,
                                    active_id,
                                )?;
                                (
                                    self.control.offer_articulated_note_on(
                                        &mut self.ingress,
                                        at,
                                        self.note,
                                        key,
                                        velocity,
                                        entry.articulation,
                                    ),
                                    None,
                                )
                            }
                        } else {
                            (
                                self.control.offer_articulated_note_on(
                                    &mut self.ingress,
                                    at,
                                    self.note,
                                    key,
                                    velocity,
                                    entry.articulation,
                                ),
                                None,
                            )
                        }
                    }
                    crate::schedule::exact::notes::Articulation::Polyphonic => {
                        if entry.legato {
                            // Rank eligible earlier live held voices on the same source &
                            // channel (`h.onset_at < at`) by `(pitch_distance, Reverse(onset_at),
                            // onset_order)` to match the exact sound contract 1-to-1.
                            let mut pred_idx: Option<(usize, (u8, u64, u64))> = None;
                            let target_key = key.as_u8();
                            for (pos, cell) in self.held.iter().enumerate() {
                                if let Some(h) = cell
                                    && h.down
                                    && h.onset_at < at
                                    && h.id.source == entry.id.source
                                    && h.channel == channel
                                    && h.identity.is_some_and(|id| {
                                        self.control.is_note_live(&self.ingress, id)
                                    })
                                {
                                    let held_key = h.key.as_u8();
                                    let dist = held_key.abs_diff(target_key);
                                    let rank =
                                        (dist, u64::MAX - h.onset_at.as_u64(), h.onset_order);
                                    if pred_idx.is_none_or(|(_, best)| rank < best) {
                                        pred_idx = Some((pos, rank));
                                    }
                                }
                            }
                            if let Some((pos, _)) = pred_idx
                                && let Some((active_id, prev_source, prev_channel)) =
                                    self.held[pos].as_mut().and_then(|prev| {
                                        let active_id = prev.identity.take()?;
                                        prev.transferred_legato = true;
                                        Some((active_id, prev.id.source, prev.channel))
                                    })
                            {
                                let prev_bend = self.source_bend(prev_source, prev_channel)?;
                                let offered = self.control.offer_expression(
                                    &mut self.ingress,
                                    at,
                                    active_id,
                                    crate::controller::NoteExpression::Legato {
                                        key,
                                        velocity,
                                        articulation: entry.articulation,
                                    },
                                );
                                self.slide(pos, active_id, prev_bend, offered)
                            } else {
                                (
                                    self.control.offer_articulated_note_on(
                                        &mut self.ingress,
                                        at,
                                        self.note,
                                        key,
                                        velocity,
                                        entry.articulation,
                                    ),
                                    None,
                                )
                            }
                        } else {
                            (
                                self.control.offer_articulated_note_on(
                                    &mut self.ingress,
                                    at,
                                    self.note,
                                    key,
                                    velocity,
                                    entry.articulation,
                                ),
                                None,
                            )
                        }
                    }
                };
                let onset_order = self.onset_seq;
                self.onset_seq = self.onset_seq.wrapping_add(1);
                self.held[index] = Some(Held {
                    id: entry.id,
                    onset_order,
                    onset_at: at,
                    channel,
                    key,
                    velocity,
                    articulation: entry.articulation,
                    down: true,
                    identity: result.ok(),
                    transferred_legato: false,
                    refused: result.is_err(),
                });
                if let Ok(identity) = result {
                    let bend = self.sources[port].bend[channel_index];
                    let needs_bend = match legato_prev_bend {
                        Some(prev) => bend != prev,
                        None => bend != crate::quantities::Cents::ZERO,
                    };
                    if needs_bend {
                        self.control
                            .offer_bend(&mut self.ingress, at, identity, bend)?;
                    }
                }
                Ok(match result {
                    Ok(_) => executed,
                    Err(refusal) => AuditionOutcome::Refused(refusal),
                })
            }
            Midi1Event::KeyRelease { key, .. } => {
                let mut selected_idx: Option<(usize, u64)> = None;
                for (position, held) in self.held.iter().enumerate() {
                    if let Some(held) = held
                        && held.id.source == entry.id.source
                        && held.channel == channel
                        && held.key == key
                        && held.down
                        && entry.target_onset.is_none_or(|target| held.id == target)
                        && selected_idx.is_none_or(|(_, serial)| held.id.serial < serial)
                    {
                        selected_idx = Some((position, held.id.serial));
                    }
                }
                let Some((rel_idx, _)) = selected_idx else {
                    return Ok(AuditionOutcome::UnmatchedRelease);
                };
                let Some(mut released) = self.held[rel_idx] else {
                    return Err(LiveInputError::Identity);
                };
                released.down = false;
                let pedal_down = self.sources[port].pedal[channel_index];
                let Some(identity) = released.identity else {
                    // An identity-free cell has no sounding voice to sustain; always clear it.
                    // For Polyphonic per-note legato under sustain, `can_stage_pending` keeps
                    // the predecessor's preview conservatively occupied until sustain lift so
                    // admission never under-counts held cells if the predecessor ended early.
                    self.held[rel_idx] = None;
                    return Ok(
                        if released.transferred_legato
                            || matches!(
                                self.articulation,
                                crate::schedule::exact::notes::Articulation::Mono
                                    | crate::schedule::exact::notes::Articulation::Legato
                                    | crate::schedule::exact::notes::Articulation::Unison
                            )
                        {
                            executed
                        } else {
                            AuditionOutcome::NotSounded
                        },
                    );
                };
                if pedal_down {
                    self.held[rel_idx] = Some(released);
                    return Ok(executed);
                }
                self.held[rel_idx] = None;
                match self.articulation {
                    crate::schedule::exact::notes::Articulation::Mono => {
                        self.control
                            .offer_held_note_off(&mut self.ingress, at, identity)?;
                        // Last-key recall: retrigger the most recently pressed still-held key.
                        if let Some(r_idx) = self.latest_down_held() {
                            let Some(rec) = self.held[r_idx] else {
                                return Err(LiveInputError::Identity);
                            };
                            let new_id = match self.control.offer_articulated_note_on(
                                &mut self.ingress,
                                at,
                                self.note,
                                rec.key,
                                rec.velocity,
                                rec.articulation,
                            ) {
                                Ok(id) => id,
                                // The held key stays silent. Playback goes on.
                                Err(refusal) => return Ok(AuditionOutcome::Refused(refusal)),
                            };
                            if let Some(cell) = self.held[r_idx].as_mut() {
                                cell.identity = Some(new_id);
                            }
                            let bend = self.source_bend(rec.id.source, rec.channel)?;
                            if bend != crate::quantities::Cents::ZERO {
                                self.control
                                    .offer_bend(&mut self.ingress, at, new_id, bend)?;
                            }
                        }
                    }
                    crate::schedule::exact::notes::Articulation::Legato => {
                        if let Some(r_idx) = self.latest_down_held() {
                            let Some(rec) = self.held[r_idx] else {
                                return Err(LiveInputError::Identity);
                            };
                            if self.control.is_note_live(&self.ingress, identity) {
                                let slide = self.control.offer_expression(
                                    &mut self.ingress,
                                    at,
                                    identity,
                                    crate::controller::NoteExpression::Legato {
                                        key: rec.key,
                                        velocity: rec.velocity,
                                        articulation: rec.articulation,
                                    },
                                );
                                if let Err(refusal) = slide {
                                    // The voice ends with its own key, and playback goes on.
                                    self.control.offer_held_note_off(
                                        &mut self.ingress,
                                        at,
                                        identity,
                                    )?;
                                    return Ok(AuditionOutcome::Refused(refusal));
                                }
                                if let Some(cell) = self.held[r_idx].as_mut() {
                                    cell.identity = Some(identity);
                                }
                                let prev_bend =
                                    self.source_bend(released.id.source, released.channel)?;
                                let rec_bend = self.source_bend(rec.id.source, rec.channel)?;
                                if rec_bend != prev_bend {
                                    self.control.offer_bend(
                                        &mut self.ingress,
                                        at,
                                        identity,
                                        rec_bend,
                                    )?;
                                }
                            } else {
                                self.control.offer_held_note_off(
                                    &mut self.ingress,
                                    at,
                                    identity,
                                )?;
                                let new_id = match self.control.offer_articulated_note_on(
                                    &mut self.ingress,
                                    at,
                                    self.note,
                                    rec.key,
                                    rec.velocity,
                                    rec.articulation,
                                ) {
                                    Ok(id) => id,
                                    // The held key stays silent. Playback goes on.
                                    Err(refusal) => return Ok(AuditionOutcome::Refused(refusal)),
                                };
                                if let Some(cell) = self.held[r_idx].as_mut() {
                                    cell.identity = Some(new_id);
                                }
                                let rec_bend = self.source_bend(rec.id.source, rec.channel)?;
                                if rec_bend != crate::quantities::Cents::ZERO {
                                    self.control.offer_bend(
                                        &mut self.ingress,
                                        at,
                                        new_id,
                                        rec_bend,
                                    )?;
                                }
                            }
                        } else {
                            self.control
                                .offer_held_note_off(&mut self.ingress, at, identity)?;
                        }
                    }
                    crate::schedule::exact::notes::Articulation::Polyphonic
                    | crate::schedule::exact::notes::Articulation::Unison => {
                        self.control
                            .offer_held_note_off(&mut self.ingress, at, identity)?;
                    }
                }
                Ok(executed)
            }
            Midi1Event::Sustain { down } => {
                if !down {
                    let scope = Some((entry.id.source, channel));
                    if self.articulation == crate::schedule::exact::notes::Articulation::Legato {
                        let mut sustained_active = None;
                        for (idx, cell) in self.held.iter().enumerate() {
                            if cell.is_some_and(|h| selected(&h, scope) && h.identity.is_some()) {
                                sustained_active = Some(idx);
                                break;
                            }
                        }
                        if let (Some(s_idx), Some(r_idx)) =
                            (sustained_active, self.latest_down_held())
                            && let Some(prev) = self.held[s_idx]
                            && let Some(identity) = prev.identity
                            && self.control.is_note_live(&self.ingress, identity)
                            && let Some(rec) = self.held[r_idx]
                        {
                            self.control.offer_expression(
                                &mut self.ingress,
                                at,
                                identity,
                                crate::controller::NoteExpression::Legato {
                                    key: rec.key,
                                    velocity: rec.velocity,
                                    articulation: rec.articulation,
                                },
                            )?;
                            self.held[s_idx] = None;
                            if let Some(cell) = self.held[r_idx].as_mut() {
                                cell.identity = Some(identity);
                            }
                            let prev_bend = self.source_bend(prev.id.source, prev.channel)?;
                            let rec_bend = self.source_bend(rec.id.source, rec.channel)?;
                            if rec_bend != prev_bend {
                                self.control.offer_bend(
                                    &mut self.ingress,
                                    at,
                                    identity,
                                    rec_bend,
                                )?;
                            }
                        }
                    }
                    self.release(at, scope, ReleaseCause::SustainLift)?;
                    if self.articulation == crate::schedule::exact::notes::Articulation::Mono
                        && !self.held.iter().flatten().any(|h| h.identity.is_some())
                        && let Some(r_idx) = self.latest_down_held()
                    {
                        let Some(rec) = self.held[r_idx] else {
                            return Err(LiveInputError::Identity);
                        };
                        let new_id = self.control.offer_articulated_note_on(
                            &mut self.ingress,
                            at,
                            self.note,
                            rec.key,
                            rec.velocity,
                            rec.articulation,
                        )?;
                        if let Some(cell) = self.held[r_idx].as_mut() {
                            cell.identity = Some(new_id);
                        }
                        let bend = self.source_bend(rec.id.source, rec.channel)?;
                        if bend != crate::quantities::Cents::ZERO {
                            self.control
                                .offer_bend(&mut self.ingress, at, new_id, bend)?;
                        }
                    }
                }
                self.sources[port].pedal[channel_index] = down;
                Ok(executed)
            }
            Midi1Event::PitchBend { value } => {
                let cents = crate::quantities::Cents::new(value.as_f32() * 200.0)
                    .map_err(|_| LiveInputError::Configuration)?;
                // Failure silences and terminates the whole callback, never reports a
                // partially applied channel bend as executed. Skip identities already
                // retired by voice stealing while keeping them on `held` so physical key
                // release still discharges their stolen-hold reservation (ADR-0058).
                for held in self.held.iter().flatten() {
                    if held.id.source == entry.id.source
                        && held.channel == channel
                        && let Some(identity) = held.identity
                        && self.control.is_note_live(&self.ingress, identity)
                    {
                        self.control
                            .offer_bend(&mut self.ingress, at, identity, cents)?;
                    }
                }
                self.sources[port].bend[channel_index] = cents;
                Ok(executed)
            }
        }
    }

    fn stage_quantum(&mut self) -> Result<(), LiveInputError> {
        let clock = self.clock();
        if !self.closed
            && let Some((at, cause)) = self.end
            && at <= clock
        {
            self.release(clock, None, cause)?;
            self.closed = true;
            self.cancel_pending_parameters();
        }
        if self.closed {
            for entry in self.entries.iter_mut().flatten() {
                if entry.outcome.is_none() && entry.staged.is_none() {
                    entry.outcome = Some(AuditionOutcome::Cancelled);
                }
            }
            return Ok(());
        }
        let end = clock
            .checked_add(FrameCount::QUANTUM)
            .map_err(|_| LiveInputError::Shape)?;
        for _ in 0..self.entries.len() {
            let mut selected: Option<(usize, Entry)> = None;
            for (index, entry) in self.entries.iter().enumerate() {
                let Some(entry) = entry else {
                    continue;
                };
                if entry.outcome.is_some() || entry.staged.is_some() || entry.nominal >= end {
                    continue;
                }
                let order = |entry: &Entry| {
                    (
                        entry.nominal,
                        self.sources
                            .iter()
                            .position(|source| source.generation == entry.id.source),
                        entry.id.serial,
                    )
                };
                if selected
                    .as_ref()
                    .is_none_or(|(_, prior)| order(entry) < order(prior))
                {
                    selected = Some((index, *entry));
                }
            }
            let Some((index, entry)) = selected else {
                break;
            };
            let outcome = self.input(entry, entry.nominal.max(clock))?;
            if let Some(Some(entry)) = self.entries.get_mut(index) {
                entry.staged = Some(outcome);
            }
        }
        Ok(())
    }

    pub fn render(&mut self, output: AudioBlockMut<'_>) -> Result<(), LiveInputError> {
        self.render_deferred(output)?;
        self.commit_outcomes();
        Ok(())
    }

    /// [`Self::render`] with the host's observation subscriptions for this plan
    /// (`HOST-INV-023`). The store is handed over for one call and only receives copies
    /// after each quantum's render, so the audio is the same with or without it. A store
    /// prepared for another plan refuses as `Configuration` and silences the output.
    pub fn render_observed(
        &mut self,
        mut output: AudioBlockMut<'_>,
        observers: &mut crate::observe::ObservationSubscriptions,
    ) -> Result<(), LiveInputError> {
        if observers.plan() != self.plan_id() {
            output.silence();
            return Err(LiveInputError::Configuration);
        }
        self.render_deferred_observed(output, Some(observers))?;
        self.commit_outcomes();
        Ok(())
    }

    /// The enclosing host commits only after its complete callback succeeds.
    pub(super) fn render_deferred(
        &mut self,
        output: AudioBlockMut<'_>,
    ) -> Result<(), LiveInputError> {
        self.render_deferred_observed(output, None)
    }

    fn render_deferred_observed(
        &mut self,
        mut output: AudioBlockMut<'_>,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), LiveInputError> {
        if self.failed {
            output.silence();
            return Err(LiveInputError::Closed);
        }
        if output.frames() == 0
            || output.layout() != self.renderer.plan().channel_layout()
            || u64::try_from(output.frames()).map_or(true, |frames| {
                frames > self.renderer.plan().maximum_block_size().as_u64()
            })
        {
            output.silence();
            return Err(LiveInputError::Shape);
        }
        let result = self.render_inner(output.reborrow(), observers);
        if result.is_err() {
            output.silence();
            self.interrupt();
        }
        result
    }

    pub(super) fn commit_outcomes(&mut self) {
        for entry in self.entries.iter_mut().flatten() {
            if let Some(outcome) = entry.staged.take() {
                entry.outcome = Some(outcome);
            }
        }
        for cell in &mut self.parameters {
            if let Some(version) = cell.staged.take() {
                cell.applied = Some(version);
            }
        }
    }

    fn render_inner(
        &mut self,
        mut output: AudioBlockMut<'_>,
        mut observers: Option<&mut crate::observe::ObservationSubscriptions>,
    ) -> Result<(), LiveInputError> {
        while output.frames() > 0 {
            let carry = self.renderer.carry_frames();
            if carry == 0 {
                self.stage_quantum()?;
            }
            let frames = output.frames().min(if carry == 0 {
                QUANTUM_FRAMES as usize
            } else {
                carry
            });
            let (block, rest) = match output.split_at_frame(frames) {
                Ok((block, rest)) => (block, Some(rest)),
                Err(block) => (block, None),
            };
            let clock = self.clock();
            let mut publication = self
                .arbiter
                .open(clock, usize::from(carry == 0))
                .map_err(ScheduledRenderError::Publication)?;
            if carry == 0 && !self.closed {
                for cell in &mut self.parameters {
                    if let Some((version, value)) = cell.pending {
                        publication
                            .charge(
                                ProducerClass::Session,
                                TimedEvent::new(
                                    crate::ingress::PerformanceIngress::envelope_for(
                                        self.renderer.epoch(),
                                        clock,
                                        crate::time::TimeSource::Arrival,
                                    ),
                                    EventPayload::SetParameter {
                                        slot: cell.slot,
                                        value,
                                    },
                                ),
                            )
                            .map_err(ScheduledRenderError::Publication)?;
                        cell.pending = None;
                        cell.staged = Some(version);
                    }
                }
            }
            self.ingress
                .drain_into(&mut publication, self.renderer.diagnostics_mut(), clock)
                .map_err(ScheduledRenderError::Publication)?;
            self.renderer
                .render_observed(block, publication.seal().events(), observers.as_deref_mut())
                .map_err(ScheduledRenderError::Render)?;
            if let Some(rest) = rest {
                output = rest;
            } else {
                break;
            }
        }
        Ok(())
    }
}

fn selected(held: &Held, scope: Option<(ConnectionGeneration, MidiChannel)>) -> bool {
    scope.is_none_or(|(source, channel)| {
        held.id.source == source && held.channel == channel && !held.down
    })
}
