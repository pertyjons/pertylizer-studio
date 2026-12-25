//! Test-only source preparation oracle from 04ff5287; never a storage grant.
//! Original preparation body SHA-256: a09b0467a7977abe5093515d552820fa1a1bde70ab6b4ef7ad0fd3d934a6b06c
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub(super) fn prepare(
    document: &ProjectDocument,
    placement: PlacementId,
    placement_pass: PlacementPass,
    transport_pass: TransportPass,
    capacity: NoteSourceCount,
    seeded: Option<&BTreeSet<NoteId>>,
) -> Result<PreparedNoteSources, NoteSourceError> {
    let Some(Placement::Pattern(placed)) = document
        .data()
        .placements
        .iter()
        .find(|p| p.id() == placement)
    else {
        return Err(NoteSourceError::Placement);
    };
    let pattern = document
        .data()
        .patterns
        .iter()
        .find(|p| p.id == placed.pattern)
        .ok_or(NoteSourceError::Placement)?;
    let mut expanded = 0_usize;
    for note in &pattern.notes {
        if seeded.is_some_and(|selected| !selected.contains(&note.id)) {
            continue;
        }
        let hits = note
            .ornament
            .as_ref()
            .map_or(1, |o| o.count.as_u32().max(1));
        if hits > MAX_SOURCE_ORNAMENT_HITS.as_u32() {
            return Err(NoteSourceError::OrnamentCapacity {
                note: note.id,
                requested: OrnamentHitCount::new(hits),
                maximum: MAX_SOURCE_ORNAMENT_HITS,
            });
        }
        expanded = expanded
            .checked_add(usize::try_from(hits).map_err(|_| NoteSourceError::CountOverflow)?)
            .ok_or(NoteSourceError::CountOverflow)?;
    }
    let required = NoteSourceCount::new(
        pattern
            .notes
            .len()
            .checked_add(expanded)
            .ok_or(NoteSourceError::CountOverflow)?,
    );
    if required > capacity {
        return Err(NoteSourceError::Capacity { required, capacity });
    }
    let by_id: BTreeMap<_, _> = pattern.notes.iter().map(|note| (note.id, note)).collect();
    let mut raw = Vec::with_capacity(pattern.notes.len());
    let mut ornamented = Vec::with_capacity(expanded);
    for id in &pattern.note_order {
        let note = by_id
            .get(id)
            .ok_or(NoteSourceError::Arithmetic { note: *id })?;
        let occurrence = document
            .note_occurrence(placement, *id, placement_pass, transport_pass)
            .map_err(|cause| NoteSourceError::Occurrence { note: *id, cause })?;
        let source = NoteSourceRecord::from_note(note, occurrence);
        if seeded.is_some_and(|selected| !selected.contains(id)) {
            raw.push(source);
            continue;
        }
        if let Some(ornament) = &note.ornament
            && ornament.count.as_u32() > 1
        {
            expand_ornament(document, &source, *id, ornament, &mut ornamented)?;
        } else {
            ornamented.push(source.clone());
        }
        raw.push(source);
    }
    ornamented.sort_by_key(NoteSourceRecord::onset);
    Ok(PreparedNoteSources { raw, ornamented })
}
fn expand_ornament(
    document: &ProjectDocument,
    source: &NoteSourceRecord,
    note: NoteId,
    ornament: &Ornament,
    out: &mut Vec<NoteSourceRecord>,
) -> Result<(), NoteSourceError> {
    let arithmetic = || NoteSourceError::Arithmetic { note };
    let count = ornament.count.as_u32();
    let spacing = ornament.spacing.as_u64().max(1);
    let span = u64::from(count - 1)
        .checked_mul(spacing)
        .ok_or_else(arithmetic)?;
    let onsets = onsets(ornament.spacing_curve, count, span)?;
    let start = source.onset.get()
        - if ornament.placement == OrnamentPlacement::LeadIn {
            i128::from(span)
        } else {
            0
        };
    for (index, offset) in onsets.iter().copied().enumerate() {
        let ordinal = u32::try_from(index).map_err(|_| arithmetic())?;
        let main = match ornament.placement {
            OrnamentPlacement::LeadIn => ordinal + 1 == count,
            OrnamentPlacement::OnBeat => ordinal == 0,
        };
        let mut hit = source.clone();
        hit.occurrence = crate::occurrence::original::append(
            document,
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
            let gap = onsets.get(index + 1).map_or(spacing, |next| next - offset);
            hit.duration = Some(TickSpan::new(
                gated_gap(gap, ornament.grace_gate)
                    .ok_or_else(arithmetic)?
                    .max(1),
            ));
            hit.legato = false;
            hit.glide = None;
            hit.expression = None;
        }
        out.push(hit);
    }
    Ok(())
}

/// Exact rational rounding followed by strict monotonic endpoint-preserving
/// spacing. Products fit u128: span <= u64::MAX and count <= 64.
pub(super) fn onsets(
    curve: OrnamentSpacing,
    count: u32,
    span: u64,
) -> Result<Vec<u64>, NoteSourceError> {
    let d = u128::from(count - 1);
    let mut out = Vec::new();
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
        out.push(onset);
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
