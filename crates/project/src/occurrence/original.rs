//! Test-only occurrence append/validation oracle from 04ff5287.
use super::*;
pub(crate) fn append(
    document: &ProjectDocument,
    source: &LogicalNoteOccurrence,
    step: EmissionStep,
) -> Result<LogicalNoteOccurrence, OccurrenceError> {
    check_occurrence(document, source)?;
    if matches!(
        check_emission(document, source, step)?,
        EmissionAction::Preserve
    ) {
        return Ok(source.clone());
    }
    let mut result = source.clone();
    result.path.push(step);
    Ok(result)
}
pub(super) fn check_occurrence(
    document: &ProjectDocument,
    source: &LogicalNoteOccurrence,
) -> Result<(), OccurrenceError> {
    if source.namespace != document.data().allocation.namespace() {
        return Err(OccurrenceError::SourceContext);
    }
    let pattern = document.occurrence_pattern_for(source.placement, source.pattern)?;
    match source.origin {
        NoteOrigin::Authored(note) => {
            if !pattern.notes.iter().any(|candidate| candidate.id == note) {
                return Err(OccurrenceError::NoteOwner);
            }
        }
        NoteOrigin::Generated { host, node, .. } => {
            if !matches!(
                document.occurrence_node(pattern, host, node)?,
                NoteGridConfig::Euclidean { .. }
            ) {
                return Err(OccurrenceError::NodeKind);
            }
        }
    }
    // Recheck the full prefix against this snapshot: old metadata cannot
    // smuggle a removed node or changed operation into a new compilation.
    let mut prefix = source.clone();
    prefix.path.clear();
    for step in &source.path {
        if matches!(
            check_emission(document, &prefix, *step)?,
            EmissionAction::Preserve
        ) {
            return Err(OccurrenceError::NonCanonicalPath);
        }
        prefix.path.push(*step);
    }
    Ok(())
}
fn check_emission(
    document: &ProjectDocument,
    source: &LogicalNoteOccurrence,
    step: EmissionStep,
) -> Result<EmissionAction, OccurrenceError> {
    let pattern = document.occurrence_pattern_for(source.placement, source.pattern)?;
    match step {
        EmissionStep::Ornament { hit, .. } => {
            if !source.path.is_empty() {
                return Err(OccurrenceError::Stage);
            }
            let NoteOrigin::Authored(id) = source.origin else {
                return Err(OccurrenceError::NodeKind);
            };
            let ornament = pattern
                .notes
                .iter()
                .find(|note| note.id == id)
                .and_then(|note| note.ornament.as_ref())
                .ok_or(OccurrenceError::Ornament)?;
            let count = ornament.count.as_u32();
            if count <= 1 {
                return Err(OccurrenceError::Ornament);
            }
            if hit.get() >= count {
                return Err(OccurrenceError::Ordinal);
            }
            let main = match ornament.placement {
                OrnamentPlacement::LeadIn => count - 1,
                OrnamentPlacement::OnBeat => 0,
            };
            if hit.get() == main {
                return Ok(EmissionAction::Preserve);
            }
        }
        EmissionStep::Node {
            host, node, role, ..
        } => {
            if let NoteHost::Note(note) = host {
                let owner = match source.origin {
                    NoteOrigin::Authored(id) => Some(id),
                    NoteOrigin::Generated {
                        host: NoteHost::Note(id),
                        ..
                    } => Some(id),
                    _ => None,
                };
                if owner != Some(note) {
                    return Err(OccurrenceError::Host);
                }
                if source.path.iter().any(|step| {
                    matches!(
                        step,
                        EmissionStep::Node {
                            host: NoteHost::Pattern(_),
                            ..
                        }
                    )
                }) {
                    return Err(OccurrenceError::Stage);
                }
            }
            let config = document.occurrence_node(pattern, host, node)?;
            let valid = match (config, role) {
                (
                    NoteGridConfig::Chord {
                        intervals,
                        selection,
                        ..
                    },
                    EmissionRole::ChordTone(index),
                ) => usize::try_from(index.get())
                    .is_ok_and(|index| index < selection.active_intervals(intervals).len()),
                (
                    NoteGridConfig::Arpeggiator(arp),
                    EmissionRole::ArpeggiatorVoice { voice: index, .. },
                ) => arp.mode == ArpMode::Chord || index.get() == 0,
                (NoteGridConfig::Delay { delay, repeats, .. }, EmissionRole::DelayEcho(index)) => {
                    delay.effective_spacing().is_some()
                        && index.get() > 0
                        && index.get() <= repeats.effective().get()
                }
                (
                    NoteGridConfig::Ratchet {
                        step_length, count, ..
                    },
                    EmissionRole::RatchetHit(index),
                ) => step_length.as_u64() > 0 && count.get() > 1 && index.get() < count.get(),
                _ => return Err(OccurrenceError::NodeKind),
            };
            if !valid {
                return Err(OccurrenceError::Ordinal);
            }
        }
    }
    Ok(EmissionAction::Append)
}
