//! Off-thread authored source preparation, before graph execution or window selection.
//! Hidden notes and negative lead-ins remain available to note-scope processing.

mod storage;
pub(crate) use storage::SelectedNoteIds;
pub use storage::{NoteSourceStorageBytes, NoteSourceStorageQuote};
use storage::{RankedSource, push, ranked, reserve};

use perty_core::MidiNote;
use thiserror::Error;

use crate::{
    document::ProjectDocument,
    identity::{GraphId, NoteId, PatternId, PlacementId},
    notes::{
        Note, NoteExpression, NoteGlide, NoteVelocity, Ornament, OrnamentDynamics,
        OrnamentHitCount, OrnamentPlacement, OrnamentSpacing, TickSpan,
    },
    occurrence::{
        EmissionOrdinal, EmissionStep, LocalNoteTick, LogicalNoteOccurrence, OccurrenceError,
        PlacementPass, TransportPass,
    },
    sampling::UnitValue,
    timeline::Placement,
};

/// Number of source records, also used as the caller's preparation capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct NoteSourceCount(usize);
impl NoteSourceCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Retained compile ceiling, never a truncating deserializer.
pub const MAX_SOURCE_ORNAMENT_HITS: OrnamentHitCount = OrnamentHitCount::new(64);

/// One source note and its complete logical name. This is neither an admitted
/// event nor a probability decision; expression and graph intent are retained.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct NoteSourceRecord {
    pub(crate) occurrence: LogicalNoteOccurrence,
    pub(crate) onset: LocalNoteTick,
    pub(crate) duration: Option<TickSpan>,
    pub(crate) pitch: MidiNote,
    pub(crate) velocity: NoteVelocity,
    legato: bool,
    glide: Option<NoteGlide>,
    expression: Option<NoteExpression>,
    note_graph: Option<GraphId>,
}
impl NoteSourceRecord {
    pub(crate) fn try_copy(&self) -> Result<Self, OccurrenceError> {
        Ok(self.copy_with_occurrence(self.occurrence.try_copy()?))
    }
    pub(crate) fn copy_with_occurrence(&self, occurrence: LogicalNoteOccurrence) -> Self {
        Self {
            occurrence,
            onset: self.onset,
            duration: self.duration,
            pitch: self.pitch,
            velocity: self.velocity,
            legato: self.legato,
            glide: self.glide.clone(),
            expression: self.expression.clone(),
            note_graph: self.note_graph,
        }
    }
    pub(crate) fn set_legato(&mut self, legato: bool) {
        self.legato = legato;
    }
    pub(crate) fn generated(
        occurrence: LogicalNoteOccurrence,
        onset: LocalNoteTick,
        duration: TickSpan,
        pitch: MidiNote,
        velocity: NoteVelocity,
    ) -> Self {
        Self {
            occurrence,
            onset,
            duration: Some(duration),
            pitch,
            velocity,
            legato: false,
            glide: None,
            expression: None,
            note_graph: None,
        }
    }
    pub const fn occurrence(&self) -> &LogicalNoteOccurrence {
        &self.occurrence
    }
    pub const fn onset(&self) -> LocalNoteTick {
        self.onset
    }
    pub const fn duration(&self) -> Option<TickSpan> {
        self.duration
    }
    pub const fn pitch(&self) -> MidiNote {
        self.pitch
    }
    pub const fn velocity(&self) -> NoteVelocity {
        self.velocity
    }
    pub const fn legato(&self) -> bool {
        self.legato
    }
    pub const fn glide(&self) -> Option<&NoteGlide> {
        self.glide.as_ref()
    }
    pub const fn expression(&self) -> Option<&NoteExpression> {
        self.expression.as_ref()
    }
    pub const fn note_graph(&self) -> Option<GraphId> {
        self.note_graph
    }
    fn from_note(note: &Note, occurrence: LogicalNoteOccurrence) -> Self {
        Self {
            occurrence,
            onset: LocalNoteTick::new(i128::from(note.start.as_u64())),
            duration: note.duration,
            pitch: note.pitch,
            velocity: note.velocity,
            legato: note.legato,
            glide: note.glide.clone(),
            expression: note.expression.clone(),
            note_graph: note.note_graph,
        }
    }
}

/// Raw notes in authored order and a stable onset-sorted ornament expansion.
/// Requested seeded expansions retain hidden notes too; a generator may request
/// raw material without unused ornament expansion. Neither applies probability or executes a
/// graph. A caller must select the correct note-scope/pattern pipeline later.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedNoteSources {
    raw: Vec<NoteSourceRecord>,
    ornamented: Vec<NoteSourceRecord>,
}
impl PreparedNoteSources {
    pub fn raw(&self) -> &[NoteSourceRecord] {
        &self.raw
    }
    pub fn ornamented(&self) -> &[NoteSourceRecord] {
        &self.ornamented
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum NoteSourceError {
    #[error("source placement is missing or is not a pattern placement")]
    Placement,
    #[error("source pattern is missing")]
    Pattern,
    #[error("source record count overflows the preparation domain")]
    CountOverflow,
    #[error("source-body storage layout overflows")]
    StorageLayout,
    #[error("source-body allocation refused for {0}")]
    StorageAllocation(&'static str),
    #[error("source-body storage grant/capacity violated for {0}")]
    StorageCapacity(&'static str),
    #[error("source preparation requires {required:?} records, capacity is {capacity:?}")]
    Capacity {
        required: NoteSourceCount,
        capacity: NoteSourceCount,
    },
    #[error("note {note:?} requests {requested:?} ornament hits, maximum is {maximum:?}")]
    OrnamentCapacity {
        note: NoteId,
        requested: OrnamentHitCount,
        maximum: OrnamentHitCount,
    },
    #[error("note {note:?} has an ornament grace pitch outside MIDI range")]
    GracePitch { note: NoteId },
    #[error("note {note:?} source arithmetic is unrepresentable")]
    Arithmetic { note: NoteId },
    #[error("note {note:?} occurrence is invalid: {cause}")]
    Occurrence {
        note: NoteId,
        #[source]
        cause: OccurrenceError,
    },
}

impl ProjectDocument {
    pub fn note_source_storage_quote(
        &self,
        placement: PlacementId,
        capacity: NoteSourceCount,
    ) -> Result<NoteSourceStorageQuote, NoteSourceError> {
        self.selected_source_storage_quote(placement, capacity, None)
    }
    pub(crate) fn selected_source_storage_quote(
        &self,
        placement: PlacementId,
        capacity: NoteSourceCount,
        seeded: Option<&SelectedNoteIds>,
    ) -> Result<NoteSourceStorageQuote, NoteSourceError> {
        NoteSourceStorageQuote::for_pattern(self.source_pattern(placement)?, capacity, seeded)
    }
    fn source_pattern(
        &self,
        placement: PlacementId,
    ) -> Result<&crate::patterns::Pattern, NoteSourceError> {
        let Some(Placement::Pattern(placed)) =
            self.data().placements.iter().find(|p| p.id() == placement)
        else {
            return Err(NoteSourceError::Placement);
        };
        self.data()
            .patterns
            .iter()
            .find(|p| p.id == placed.pattern)
            .ok_or(NoteSourceError::Placement)
    }

    fn source_pattern_by_id(
        &self,
        pattern: PatternId,
    ) -> Result<&crate::patterns::Pattern, NoteSourceError> {
        self.data()
            .patterns
            .iter()
            .find(|p| p.id == pattern)
            .ok_or(NoteSourceError::Pattern)
    }

    /// Prepare all authored sources for a placed pattern/pass. Capacity counts
    /// raw plus expanded records. Failure returns no partial output and never
    /// mutates the immutable document. No placement transform/window is applied.
    pub fn prepare_note_sources(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        capacity: NoteSourceCount,
    ) -> Result<PreparedNoteSources, NoteSourceError> {
        self.prepare_selected_sources(placement, placement_pass, transport_pass, capacity, None)
    }

    pub(crate) fn prepare_selected_sources(
        &self,
        placement: PlacementId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        capacity: NoteSourceCount,
        seeded: Option<&SelectedNoteIds>,
    ) -> Result<PreparedNoteSources, NoteSourceError> {
        let pattern = self.source_pattern(placement)?;
        self.prepare_selected_sources_for_pattern(
            Some(placement),
            pattern,
            placement_pass,
            transport_pass,
            capacity,
            seeded,
        )
    }

    pub(crate) fn prepare_selected_pattern_sources(
        &self,
        pattern: PatternId,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        capacity: NoteSourceCount,
        seeded: Option<&SelectedNoteIds>,
    ) -> Result<PreparedNoteSources, NoteSourceError> {
        let pattern = self.source_pattern_by_id(pattern)?;
        self.prepare_selected_sources_for_pattern(
            None,
            pattern,
            placement_pass,
            transport_pass,
            capacity,
            seeded,
        )
    }

    fn prepare_selected_sources_for_pattern(
        &self,
        placement: Option<PlacementId>,
        pattern: &crate::patterns::Pattern,
        placement_pass: PlacementPass,
        transport_pass: TransportPass,
        capacity: NoteSourceCount,
        seeded: Option<&SelectedNoteIds>,
    ) -> Result<PreparedNoteSources, NoteSourceError> {
        let quote = NoteSourceStorageQuote::for_pattern(pattern, capacity, seeded)?;
        let mut raw = reserve(quote.raw_records().get(), "raw sources")?;
        let mut ornamented = reserve(quote.expanded_records().get(), "expanded sources")?;
        let mut builder = reserve(quote.expanded_records().get(), "ranked sources")?;
        for id in &pattern.note_order {
            // Validated roots sort this pool by identity; note_order separately
            // supplies authored order. No lookup table or identity is rebuilt.
            let index = pattern
                .notes
                .binary_search_by_key(id, |note| note.id)
                .map_err(|_| NoteSourceError::Arithmetic { note: *id })?;
            let note = pattern
                .notes
                .get(index)
                .ok_or(NoteSourceError::Arithmetic { note: *id })?;
            let occurrence = match placement {
                Some(placement) => {
                    self.note_occurrence(placement, *id, placement_pass, transport_pass)
                }
                None => {
                    self.pattern_note_occurrence(pattern.id, *id, placement_pass, transport_pass)
                }
            }
            .map_err(|cause| NoteSourceError::Occurrence { note: *id, cause })?;
            let source = NoteSourceRecord::from_note(note, occurrence);
            if seeded.is_some_and(|selected| !selected.contains(id)) {
                push(&mut raw, source, "raw sources")?;
                continue;
            }
            if let Some(ornament) = &note.ornament
                && ornament.count.as_u32() > 1
            {
                expand_ornament(self, &source, *id, ornament, &mut builder)?;
            } else {
                ranked(&mut builder, source.clone())?;
            }
            push(&mut raw, source, "raw sources")?;
        }
        builder.sort_unstable_by_key(|item| (item.record.onset(), item.ordinal));
        for item in builder.drain(..) {
            push(&mut ornamented, item.record, "expanded sources")?;
        }
        drop(builder);
        Ok(PreparedNoteSources { raw, ornamented })
    }
}

fn expand_ornament(
    document: &ProjectDocument,
    source: &NoteSourceRecord,
    note: NoteId,
    ornament: &Ornament,
    out: &mut Vec<RankedSource>,
) -> Result<(), NoteSourceError> {
    let arithmetic = || NoteSourceError::Arithmetic { note };
    let count = ornament.count.as_u32();
    let spacing = ornament.spacing.as_u64().max(1);
    let span = u64::from(count - 1)
        .checked_mul(spacing)
        .ok_or_else(arithmetic)?;
    let onsets = ornament_onsets(ornament.spacing_curve, count, span)?;
    let start = source.onset.get()
        - if ornament.placement == OrnamentPlacement::LeadIn {
            i128::from(span)
        } else {
            0
        };
    for (index, offset) in onsets.as_slice().iter().copied().enumerate() {
        let ordinal = u32::try_from(index).map_err(|_| arithmetic())?;
        let main = match ornament.placement {
            OrnamentPlacement::LeadIn => ordinal + 1 == count,
            OrnamentPlacement::OnBeat => ordinal == 0,
        };
        let mut hit = source.clone();
        hit.occurrence = document
            .append_note_emission(
                &source.occurrence,
                EmissionStep::Ornament {
                    hit: EmissionOrdinal::new(ordinal),
                },
            )
            .map_err(|cause| NoteSourceError::Occurrence { note, cause })?;
        hit.onset = LocalNoteTick::new(start + i128::from(offset));
        hit.velocity = ornament_velocity(source.velocity, ornament.dynamics, ordinal, count)
            .ok_or_else(arithmetic)?;
        if !main {
            hit.pitch =
                grace_pitch(source.pitch, ornament).ok_or(NoteSourceError::GracePitch { note })?;
            let gap = onsets
                .as_slice()
                .get(index + 1)
                .map_or(spacing, |next| next - offset);
            hit.duration = Some(TickSpan::new(
                gated_gap(gap, ornament.grace_gate)
                    .ok_or_else(arithmetic)?
                    .max(1),
            ));
            hit.legato = false;
            hit.glide = None;
            hit.expression = None;
        }
        ranked(out, hit)?;
    }
    Ok(())
}

// The policy is 64, representable on every supported target.
const ONSET_CAPACITY: usize = MAX_SOURCE_ORNAMENT_HITS.as_u32() as usize;
struct OrnamentOnsets {
    values: [u64; ONSET_CAPACITY],
    len: usize,
}
impl OrnamentOnsets {
    fn as_slice(&self) -> &[u64] {
        &self.values[..self.len]
    }
}
/// Exact rational rounding followed by strict monotonic endpoint-preserving
/// spacing. Products fit u128: span <= u64::MAX and count <= 64.
fn ornament_onsets(
    curve: OrnamentSpacing,
    count: u32,
    span: u64,
) -> Result<OrnamentOnsets, NoteSourceError> {
    let len = usize::try_from(count).map_err(|_| NoteSourceError::CountOverflow)?;
    if !(2..=ONSET_CAPACITY).contains(&len) || span < u64::from(count - 1) {
        return Err(NoteSourceError::CountOverflow);
    }
    let d = u128::from(count - 1);
    let mut out = OrnamentOnsets {
        values: [0; ONSET_CAPACITY],
        len,
    };
    let mut previous = None;
    for k in 0..count {
        let k128 = u128::from(k);
        let (numerator, denominator) = match curve {
            OrnamentSpacing::Even => (k128, d),
            OrnamentSpacing::Accelerate => (2 * k128 * d - k128 * k128, d * d),
            OrnamentSpacing::Decelerate => (k128 * k128, d * d),
        };
        let product = u128::from(span) * numerator;
        let rounded = (product + denominator / 2) / denominator;
        let rounded = u64::try_from(rounded).map_err(|_| NoteSourceError::CountOverflow)?;
        let lower = previous.map_or(0, |p| p + 1);
        let upper = span - u64::from(count - 1 - k);
        let onset = rounded.clamp(lower, upper);
        let index = usize::try_from(k).map_err(|_| NoteSourceError::CountOverflow)?;
        *out.values
            .get_mut(index)
            .ok_or(NoteSourceError::CountOverflow)? = onset;
        previous = Some(onset);
    }
    Ok(out)
}

/// Exact floor of gap * binary32 gate. Very small subnormal gates have a shift
/// >= 128, whose exact product floor is zero (the product has at most 88 bits).
pub(crate) fn gated_gap(gap: u64, gate: UnitValue) -> Option<u64> {
    let bits = gate.as_normalized().as_f32().to_bits();
    let exponent = (bits >> 23) & 255;
    let fraction = bits & 0x7f_ffff;
    let (mantissa, shift) = if exponent == 0 {
        (fraction, 149)
    } else {
        (fraction | 0x80_0000, 150 - exponent)
    };
    let product = u128::from(gap) * u128::from(mantissa);
    u64::try_from(product.checked_shr(shift).unwrap_or(0)).ok()
}

fn ornament_velocity(
    source: NoteVelocity,
    dynamics: OrnamentDynamics,
    k: u32,
    count: u32,
) -> Option<NoteVelocity> {
    let t = f32::from(u8::try_from(k).ok()?) / f32::from(u8::try_from(count - 1).ok()?);
    let factor = match dynamics {
        OrnamentDynamics::Flat => 1.0,
        OrnamentDynamics::Crescendo => 0.35 + (1.0 - 0.35) * t,
        OrnamentDynamics::Decrescendo => 1.0 - (1.0 - 0.35) * t,
    };
    UnitValue::try_from(source.as_unit().as_normalized().as_f32() * factor)
        .ok()
        .map(NoteVelocity::new)
}

#[allow(clippy::cast_possible_truncation)] // Rounded value is integral and checked within [-127, 127].
fn grace_pitch(source: MidiNote, ornament: &Ornament) -> Option<MidiNote> {
    let offset = libm::roundf(ornament.pitch_offset.as_semitones().as_f32());
    if !(-127.0..=127.0).contains(&offset) {
        return None;
    }
    let midi = i16::from(source.as_u8()) + offset as i16;
    let midi = u8::try_from(midi).ok()?;
    MidiNote::new(midi).ok()
}

#[cfg(test)]
mod original;

#[cfg(test)]
mod tests;
