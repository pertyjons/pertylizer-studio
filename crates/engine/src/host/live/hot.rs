//! Fixed-custody audition admission and rendering; no owner is freed on this path.
use super::{
    AuditionId, AuditionOutcome, ConnectionGeneration, Entry, Held, LiveInputError,
    LiveInputStream, Midi1Input, MidiChannel, PreviewHeld, ReleaseCause,
};
use crate::{
    controller::NoteExpression,
    identity::NoteIdentity,
    ingress::IngressRefused,
    midi_input::Midi1Event,
    publish::ProducerClass,
    quantities::{Cents, MidiNote},
    render::{AudioBlockMut, EventPayload, TimedEvent},
    schedule::{ScheduledRenderError, exact::notes::Articulation},
    time::{FrameCount, QUANTUM_FRAMES, SampleTime},
};

type AutomationWrite = (
    crate::plan::ParameterSlot,
    crate::quantities::ParameterValue,
);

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
        let recalls = matches!(self.articulation, Articulation::Mono | Articulation::Legato);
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
                    // This onset can end or take the voice of another key, but it can also be
                    // refused or withdrawn. Keep `identity_possible` true for that key, so that
                    // the preview never counts too few held cells under a sustain pedal.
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
                                Articulation::Mono | Articulation::Legato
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
                        && matches!(self.articulation, Articulation::Mono | Articulation::Legato)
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
                Midi1Event::Sustain { down: true }
                | Midi1Event::PitchBend { .. }
                | Midi1Event::Control { .. }
                | Midi1Event::ChannelPressure { .. }
                | Midi1Event::PolyPressure { .. }
                | Midi1Event::ResetControllers => {}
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
    ) -> Result<Cents, LiveInputError> {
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

    /// Offers a note and the bend of its channel. Both are taken, or neither is.
    fn onset(
        &mut self,
        at: SampleTime,
        key: MidiNote,
        velocity: crate::quantities::Velocity,
        articulation: crate::articulation::PreparedVoiceArticulation,
        bend: Cents,
    ) -> Result<Result<NoteIdentity, IngressRefused>, LiveInputError> {
        let bent = bend != Cents::ZERO;
        self.ingress.withhold_bend(bent);
        let offered = self.control.offer_articulated_note_on(
            &mut self.ingress,
            at,
            self.note,
            key,
            velocity,
            articulation,
        );
        self.ingress.withhold_bend(false);
        if let Ok(voice) = offered
            && bent
        {
            self.control
                .offer_bend(&mut self.ingress, at, voice, bend)?;
        }
        Ok(offered)
    }

    /// Slides a voice to another key and to the bend of its channel. Both are taken, or
    /// neither is, so that a voice never sounds with one key and the bend of another.
    fn slide(
        &mut self,
        at: SampleTime,
        voice: NoteIdentity,
        expression: NoteExpression,
        from: Cents,
        to: Cents,
    ) -> Result<Result<(), IngressRefused>, LiveInputError> {
        let bent = from != to;
        self.ingress.withhold_bend(bent);
        let offered = self
            .control
            .offer_expression(&mut self.ingress, at, voice, expression);
        self.ingress.withhold_bend(false);
        if offered.is_ok() && bent {
            self.control.offer_bend(&mut self.ingress, at, voice, to)?;
        }
        Ok(offered)
    }

    /// Slides the voice of the held key at `pos` to a new onset. When that is refused, the
    /// held key keeps the voice, and only the new note is lost.
    fn slide_from(
        &mut self,
        at: SampleTime,
        pos: usize,
        expression: NoteExpression,
        bend: Cents,
    ) -> Result<Result<NoteIdentity, IngressRefused>, LiveInputError> {
        let Some((held, voice)) = self
            .held
            .get(pos)
            .copied()
            .flatten()
            .and_then(|held| Some((held, held.identity?)))
        else {
            return Err(LiveInputError::Identity);
        };
        let from = self.source_bend(held.id.source, held.channel)?;
        let offered = self.slide(at, voice, expression, from, bend)?;
        if offered.is_ok()
            && let Some(cell) = self.held.get_mut(pos).and_then(Option::as_mut)
        {
            cell.identity = None;
            cell.transferred_legato = true;
        }
        Ok(offered.map(|()| voice))
    }

    /// Slides the voice of a released key back to the held key at `pos`.
    fn slide_back(
        &mut self,
        at: SampleTime,
        released: &Held,
        voice: NoteIdentity,
        pos: usize,
    ) -> Result<Option<IngressRefused>, LiveInputError> {
        let Some(held) = self.held.get(pos).copied().flatten() else {
            return Err(LiveInputError::Identity);
        };
        let from = self.source_bend(released.id.source, released.channel)?;
        let to = self.source_bend(held.id.source, held.channel)?;
        let expression = NoteExpression::Legato {
            key: held.key,
            velocity: held.velocity,
            articulation: held.articulation,
        };
        if let Err(refusal) = self.slide(at, voice, expression, from, to)? {
            return Ok(Some(refusal));
        }
        if let Some(cell) = self.held.get_mut(pos).and_then(Option::as_mut) {
            cell.identity = Some(voice);
        }
        Ok(None)
    }

    /// Starts the latest key that is still down again. After a refusal it stays silent.
    fn recall(&mut self, at: SampleTime) -> Result<Option<IngressRefused>, LiveInputError> {
        let Some(pos) = self.latest_down_held() else {
            return Ok(None);
        };
        let Some(held) = self.held.get(pos).copied().flatten() else {
            return Err(LiveInputError::Identity);
        };
        let bend = self.source_bend(held.id.source, held.channel)?;
        match self.onset(at, held.key, held.velocity, held.articulation, bend)? {
            Ok(voice) => {
                if let Some(cell) = self.held.get_mut(pos).and_then(Option::as_mut) {
                    cell.identity = Some(voice);
                }
                Ok(None)
            }
            Err(refusal) => Ok(Some(refusal)),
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
                let bend = self.sources[port].bend[channel_index];
                let expression = NoteExpression::Legato {
                    key,
                    velocity,
                    articulation: entry.articulation,
                };
                let slide_pos = match self.articulation {
                    Articulation::Mono | Articulation::Unison if !entry.legato => {
                        for cell in self.held.iter_mut().flatten() {
                            if let Some(old_id) = cell.identity.take() {
                                self.control
                                    .offer_held_note_off(&mut self.ingress, at, old_id)?;
                            }
                        }
                        None
                    }
                    Articulation::Mono | Articulation::Unison | Articulation::Legato => {
                        let mut existing = None;
                        for (pos, cell) in self.held.iter_mut().enumerate() {
                            if let Some(held) = cell
                                && let Some(voice) = held.identity
                            {
                                if self.control.is_note_live(&self.ingress, voice) {
                                    existing = Some(pos);
                                } else {
                                    held.identity = None;
                                    self.control.offer_held_note_off(
                                        &mut self.ingress,
                                        at,
                                        voice,
                                    )?;
                                }
                                break;
                            }
                        }
                        existing
                    }
                    Articulation::Polyphonic if entry.legato => {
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
                                && h.identity
                                    .is_some_and(|id| self.control.is_note_live(&self.ingress, id))
                            {
                                let held_key = h.key.as_u8();
                                let dist = held_key.abs_diff(target_key);
                                let rank = (dist, u64::MAX - h.onset_at.as_u64(), h.onset_order);
                                if pred_idx.is_none_or(|(_, best)| rank < best) {
                                    pred_idx = Some((pos, rank));
                                }
                            }
                        }
                        pred_idx.map(|(pos, _)| pos)
                    }
                    Articulation::Polyphonic => None,
                };
                let result = match slide_pos {
                    Some(pos) => self.slide_from(at, pos, expression, bend)?,
                    None => self.onset(at, key, velocity, entry.articulation, bend)?,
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
                                Articulation::Mono | Articulation::Legato | Articulation::Unison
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
                    Articulation::Mono => {
                        self.control
                            .offer_held_note_off(&mut self.ingress, at, identity)?;
                        // Last-key recall: retrigger the most recently pressed still-held key.
                        if let Some(refusal) = self.recall(at)? {
                            return Ok(AuditionOutcome::Refused(refusal));
                        }
                    }
                    Articulation::Legato => {
                        if let Some(r_idx) = self.latest_down_held()
                            && self.control.is_note_live(&self.ingress, identity)
                        {
                            if let Some(refusal) =
                                self.slide_back(at, &released, identity, r_idx)?
                            {
                                // The voice ends with its own key, and playback goes on.
                                self.control.offer_held_note_off(
                                    &mut self.ingress,
                                    at,
                                    identity,
                                )?;
                                return Ok(AuditionOutcome::Refused(refusal));
                            }
                        } else {
                            self.control
                                .offer_held_note_off(&mut self.ingress, at, identity)?;
                            if let Some(refusal) = self.recall(at)? {
                                return Ok(AuditionOutcome::Refused(refusal));
                            }
                        }
                    }
                    Articulation::Polyphonic | Articulation::Unison => {
                        self.control
                            .offer_held_note_off(&mut self.ingress, at, identity)?;
                    }
                }
                Ok(executed)
            }
            Midi1Event::Sustain { down } => {
                // The pedal goes up also when the voice cannot return to a held key.
                let mut refused = None;
                if !down {
                    let scope = Some((entry.id.source, channel));
                    if self.articulation == Articulation::Legato {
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
                        {
                            // After a refusal the release below ends the voice.
                            refused = self.slide_back(at, &prev, identity, r_idx)?;
                            if refused.is_none() {
                                self.held[s_idx] = None;
                            }
                        }
                    }
                    // Only a voice that this pedal held can return to a held key.
                    let sustained = self
                        .held
                        .iter()
                        .flatten()
                        .any(|held| selected(held, scope) && held.identity.is_some());
                    self.release(at, scope, ReleaseCause::SustainLift)?;
                    if self.articulation == Articulation::Mono
                        && sustained
                        && !self.held.iter().flatten().any(|h| h.identity.is_some())
                    {
                        refused = self.recall(at)?;
                    }
                }
                self.sources[port].pedal[channel_index] = down;
                Ok(refused.map_or(executed, AuditionOutcome::Refused))
            }
            _ => self.expression(entry, at, port),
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
        if observers.plan() != self.control.plan_id() {
            output.silence();
            return Err(LiveInputError::Configuration);
        }
        self.render_deferred_observed(output, Some(observers), &[])?;
        self.commit_outcomes();
        Ok(())
    }

    /// The enclosing host commits only after its complete callback succeeds.
    pub(super) fn render_deferred(
        &mut self,
        output: AudioBlockMut<'_>,
    ) -> Result<(), LiveInputError> {
        self.render_deferred_observed(output, None, &[])
    }

    /// Render a live loop with the prepared lane values for the next quantum.
    /// The caller splits at quantum boundaries. Carried audio is already rendered.
    pub fn render_automated(
        &mut self,
        mut output: AudioBlockMut<'_>,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
        writes: &[AutomationWrite],
    ) -> Result<(), LiveInputError> {
        let plan = self.control.plan();
        let invalid = |&(slot, value): &AutomationWrite| {
            slot.plan() != plan.id()
                || plan
                    .parameter_targets()
                    .get(slot.index())
                    .is_none_or(|target| {
                        target.write_policy == crate::plan::ParameterWritePolicy::NoteContext
                            || !target.unit.admits(value)
                    })
        };
        if observers.as_ref().is_some_and(|o| o.plan() != plan.id())
            || output.frames() > QUANTUM_FRAMES as usize
            || writes.len() > plan.compiled_event_share().get() as usize
            || writes.iter().any(invalid)
        {
            output.silence();
            return Err(LiveInputError::Configuration);
        }
        self.render_deferred_observed(output, observers, writes)?;
        self.commit_outcomes();
        Ok(())
    }

    fn render_deferred_observed(
        &mut self,
        mut output: AudioBlockMut<'_>,
        observers: Option<&mut crate::observe::ObservationSubscriptions>,
        writes: &[AutomationWrite],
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
        let result = self.render_inner(output.reborrow(), observers, writes);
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
        writes: &[AutomationWrite],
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
                for &(slot, value) in writes {
                    publication
                        .charge(
                            ProducerClass::Compiled,
                            TimedEvent::new(
                                crate::ingress::PerformanceIngress::envelope_for(
                                    self.renderer.epoch(),
                                    clock,
                                    crate::time::TimeSource::Arrival,
                                ),
                                EventPayload::SetParameter { slot, value },
                            ),
                        )
                        .map_err(ScheduledRenderError::Publication)?;
                }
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
                                    EventPayload::SetSetting {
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
