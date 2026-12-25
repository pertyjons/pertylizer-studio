//! Logical note occurrences and emission paths.
use super::*;

#[test]
fn logical_note_sources_keep_full_namespace_placement_passes_and_authored_identity() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = occurrence_fixture();
    let pattern = &document.data().patterns[0];
    let zero = PlacementPass::new(0);
    let transport = TransportPass::new(0);
    assert_eq!(pattern.notes[0].pitch, pattern.notes[1].pitch);
    let first = document
        .note_occurrence(placement, pattern.notes[0].id, zero, transport)
        .unwrap();
    let second = document
        .note_occurrence(placement, pattern.notes[1].id, zero, transport)
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(first.namespace(), document.data().allocation.namespace());
    assert_eq!(first.placement(), Some(placement));
    assert_eq!(first.pattern(), pattern.id);
    assert_eq!(first.origin(), NoteOrigin::Authored(pattern.notes[0].id));
    assert!(first.path().is_empty());
    assert_ne!(
        first,
        document
            .note_occurrence(
                placement,
                pattern.notes[0].id,
                PlacementPass::new(1),
                transport
            )
            .unwrap()
    );
    assert_ne!(
        first,
        document
            .note_occurrence(placement, pattern.notes[0].id, zero, TransportPass::new(1))
            .unwrap()
    );
    let mut namespace = serde_json::to_value(document.candidate()).unwrap();
    namespace["allocation"]["namespace"] =
        serde_json::to_value(ProjectNamespace::from_bytes([42; 16])).unwrap();
    let other = serde_json::from_value::<ProjectCandidate>(namespace)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_ne!(
        first,
        other
            .note_occurrence(placement, pattern.notes[0].id, zero, transport)
            .unwrap()
    );
    let mut copied = document.candidate();
    let authority = AllocationAuthority::open(copied.allocation.clone());
    let mut batch = authority.begin();
    let mut placement_copy = copied.placements[0].clone();
    let perty_project::timeline::Placement::Pattern(p) = &mut placement_copy else {
        panic!()
    };
    p.id = mint(&mut batch);
    let copied_id = p.id;
    copied.placements.push(placement_copy);
    copied.allocation = batch.candidate_snapshot(&authority).unwrap();
    let copied = copied.validate(&assets).unwrap();
    assert_ne!(
        first,
        copied
            .note_occurrence(copied_id, pattern.notes[0].id, zero, transport)
            .unwrap()
    );
}

#[test]
fn generated_sources_name_host_node_and_trigger_without_storage_positions() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = occurrence_fixture();
    let pattern = &document.data().patterns[0];
    let node = document.data().note_graphs[0].nodes[4].id;
    let source = document
        .generated_occurrence(
            placement,
            NoteHost::Pattern(pattern.id),
            node,
            LocalNoteTick::new(240),
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    assert_ne!(
        source,
        document
            .generated_occurrence(
                placement,
                NoteHost::Pattern(pattern.id),
                node,
                LocalNoteTick::new(480),
                PlacementPass::new(0),
                TransportPass::new(0)
            )
            .unwrap()
    );
    let note_source = document
        .generated_occurrence(
            placement,
            NoteHost::Note(pattern.notes[0].id),
            node,
            LocalNoteTick::new(240),
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    assert_ne!(source, note_source);
    assert_ne!(
        note_source,
        document
            .generated_occurrence(
                placement,
                NoteHost::Note(pattern.notes[1].id),
                node,
                LocalNoteTick::new(240),
                PlacementPass::new(0),
                TransportPass::new(0)
            )
            .unwrap()
    );
    let mut reordered = document.candidate();
    reordered.patterns[0].notes.reverse();
    reordered.note_graphs[0].nodes.reverse();
    reordered.note_graphs[0].edges.reverse();
    reordered.tracks.reverse();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(
        source,
        reordered
            .generated_occurrence(
                placement,
                NoteHost::Pattern(pattern.id),
                node,
                LocalNoteTick::new(240),
                PlacementPass::new(0),
                TransportPass::new(0)
            )
            .unwrap()
    );
    assert_eq!(
        document.generated_occurrence(
            placement,
            NoteHost::Pattern(pattern.id),
            document.data().note_graphs[0].nodes[0].id,
            LocalNoteTick::new(0),
            PlacementPass::new(0),
            TransportPass::new(0)
        ),
        Err(OccurrenceError::NodeKind)
    );
}

#[test]
fn semantic_emission_paths_keep_shared_node_scopes_and_branches_distinct() {
    use perty_project::occurrence::*;
    let (document, _, placement) = occurrence_fixture();
    let pattern = &document.data().patterns[0];
    let note = pattern.notes[0].id;
    let chord = document.data().note_graphs[0].nodes[1].id;
    let source = document
        .note_occurrence(
            placement,
            note,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    let step = |host, ordinal| EmissionStep::Node {
        host,
        node: chord,
        role: EmissionRole::ChordTone(EmissionOrdinal::new(ordinal)),
    };
    let note_scoped = document
        .append_note_emission(&source, step(NoteHost::Note(note), 0))
        .unwrap();
    let pattern_scoped = document
        .append_note_emission(&source, step(NoteHost::Pattern(pattern.id), 0))
        .unwrap();
    assert_ne!(note_scoped, pattern_scoped);
    assert_ne!(
        pattern_scoped,
        document
            .append_note_emission(&source, step(NoteHost::Pattern(pattern.id), 1))
            .unwrap()
    );
    let both = document
        .append_note_emission(&note_scoped, step(NoteHost::Pattern(pattern.id), 0))
        .unwrap();
    assert_eq!(
        both.path(),
        &[
            step(NoteHost::Note(note), 0),
            step(NoteHost::Pattern(pattern.id), 0)
        ]
    );
    assert_eq!(
        document.append_note_emission(&pattern_scoped, step(NoteHost::Note(note), 0)),
        Err(OccurrenceError::Stage)
    );
    assert_eq!(
        document.append_note_emission(&source, step(NoteHost::Note(pattern.notes[1].id), 0)),
        Err(OccurrenceError::Host)
    );
    assert_eq!(
        document.append_note_emission(&source, step(NoteHost::Pattern(pattern.id), 3)),
        Err(OccurrenceError::Ordinal)
    );
}

#[test]
fn stale_or_foreign_occurrence_paths_cannot_be_extended_in_a_new_snapshot() {
    use perty_project::note_grid::NoteGridConfig;
    use perty_project::occurrence::*;
    let (document, assets, placement) = occurrence_fixture();
    let pattern = &document.data().patterns[0];
    let chord = document.data().note_graphs[0].nodes[1].id;
    let source = document
        .note_occurrence(
            placement,
            pattern.notes[0].id,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    let step = EmissionStep::Node {
        host: NoteHost::Pattern(pattern.id),
        node: chord,
        role: EmissionRole::ChordTone(EmissionOrdinal::new(0)),
    };
    let derived = document.append_note_emission(&source, step).unwrap();
    let mut changed = document.candidate();
    changed.note_graphs[0].nodes[1].config = NoteGridConfig::Script {
        source: String::new(),
    };
    let changed = changed.validate(&assets).unwrap();
    assert_eq!(
        changed.append_note_emission(&derived, step),
        Err(OccurrenceError::NodeKind)
    );
    let dsp_step = EmissionStep::Node {
        host: NoteHost::Pattern(pattern.id),
        node: document.data().instruments[0].patch.graph.nodes[0].id,
        role: EmissionRole::ChordTone(EmissionOrdinal::new(0)),
    };
    assert_eq!(
        document.append_note_emission(&source, dsp_step),
        Err(OccurrenceError::NodeOwner)
    );
    let mut other = serde_json::to_value(document.candidate()).unwrap();
    other["allocation"]["namespace"] =
        serde_json::to_value(ProjectNamespace::from_bytes([43; 16])).unwrap();
    let other = serde_json::from_value::<ProjectCandidate>(other)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(
        other.append_note_emission(&source, step),
        Err(OccurrenceError::SourceContext)
    );
}

#[test]
fn logical_emission_roles_validate_ordinals_without_truncating_native_intent() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].ornament = Some(Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(240),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::LeadIn,
        pitch_offset: PitchOffset::try_from(Semitones::new(0.0).unwrap()).unwrap(),
        grace_gate: unit(0.5),
    });
    let document = candidate.validate(&assets).unwrap();
    let pattern = &document.data().patterns[0];
    let source = document
        .note_occurrence(
            placement,
            pattern.notes[0].id,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    let ornament = |index| EmissionStep::Ornament {
        hit: EmissionOrdinal::new(index),
    };
    assert_ne!(
        document.append_note_emission(&source, ornament(0)).unwrap(),
        document.append_note_emission(&source, ornament(1)).unwrap()
    );
    assert_eq!(
        document.append_note_emission(&source, ornament(3)),
        Err(OccurrenceError::Ordinal)
    );
    for (node_index, valid_role, invalid_role) in [
        (
            2,
            EmissionRole::ArpeggiatorVoice {
                step_tick: LocalNoteTick::new(1920),
                voice: EmissionOrdinal::new(0),
            },
            EmissionRole::ArpeggiatorVoice {
                step_tick: LocalNoteTick::new(1920),
                voice: EmissionOrdinal::new(1),
            },
        ),
        (
            10,
            EmissionRole::DelayEcho(EmissionOrdinal::new(16)),
            EmissionRole::DelayEcho(EmissionOrdinal::new(0)),
        ),
        (
            11,
            EmissionRole::RatchetHit(EmissionOrdinal::new(31)),
            EmissionRole::RatchetHit(EmissionOrdinal::new(32)),
        ),
    ] {
        let step = |role| EmissionStep::Node {
            host: NoteHost::Pattern(pattern.id),
            node: document.data().note_graphs[0].nodes[node_index].id,
            role,
        };
        let emitted = document
            .append_note_emission(&source, step(valid_role))
            .unwrap();
        assert_eq!(emitted.path(), &[step(valid_role)]);
        assert_eq!(
            document.append_note_emission(&source, step(invalid_role)),
            Err(OccurrenceError::Ordinal)
        );
        assert_eq!(
            document.append_note_emission(&emitted, ornament(0)),
            Err(OccurrenceError::Stage)
        );
    }
}

#[test]
fn logical_sources_cover_negative_derived_time_and_distinct_arpeggiator_steps() {
    use perty_project::occurrence::*;
    let (document, _, placement) = occurrence_fixture();
    let pattern = &document.data().patterns[0];
    let graph = &document.data().note_graphs[0];
    let generated = document
        .generated_occurrence(
            placement,
            NoteHost::Pattern(pattern.id),
            graph.nodes[4].id,
            LocalNoteTick::new(-240),
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    assert!(
        matches!(generated.origin(), NoteOrigin::Generated { trigger, .. } if trigger.get() == -240)
    );
    let source = document
        .note_occurrence(
            placement,
            pattern.notes[0].id,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    let step = |tick| EmissionStep::Node {
        host: NoteHost::Pattern(pattern.id),
        node: graph.nodes[2].id,
        role: EmissionRole::ArpeggiatorVoice {
            step_tick: LocalNoteTick::new(tick),
            voice: EmissionOrdinal::new(0),
        },
    };
    assert_ne!(
        document.append_note_emission(&source, step(1920)).unwrap(),
        document.append_note_emission(&source, step(2160)).unwrap()
    );
    assert!(document.append_note_emission(&source, step(-240)).is_ok());
}

#[test]
fn ornament_main_hit_has_one_canonical_source_name_and_stale_aliases_refuse() {
    use perty_project::occurrence::*;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(0);
    candidate.patterns[0].notes[0].ornament = Some(Ornament {
        count: OrnamentHitCount::new(3),
        spacing: TickSpan::new(240),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Flat,
        placement: OrnamentPlacement::LeadIn,
        pitch_offset: PitchOffset::try_from(Semitones::new(0.0).unwrap()).unwrap(),
        grace_gate: unit(0.5),
    });
    let document = candidate.validate(&assets).unwrap();
    let pattern = &document.data().patterns[0];
    let source = document
        .note_occurrence(
            placement,
            pattern.notes[0].id,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    assert_eq!(
        document
            .append_note_emission(
                &source,
                EmissionStep::Ornament {
                    hit: EmissionOrdinal::new(2)
                }
            )
            .unwrap(),
        source
    );
    let grace = document
        .append_note_emission(
            &source,
            EmissionStep::Ornament {
                hit: EmissionOrdinal::new(0),
            },
        )
        .unwrap();
    assert_ne!(grace, source); // Its derived onset is before zero; no unsigned time is required to name it.
    let delay = EmissionStep::Node {
        host: NoteHost::Pattern(pattern.id),
        node: document.data().note_graphs[0].nodes[10].id,
        role: EmissionRole::DelayEcho(EmissionOrdinal::new(1)),
    };
    assert!(document.append_note_emission(&grace, delay).is_ok());
    let mut changed = document.candidate();
    changed.patterns[0].notes[0]
        .ornament
        .as_mut()
        .unwrap()
        .placement = OrnamentPlacement::OnBeat;
    let changed = changed.validate(&assets).unwrap();
    assert_eq!(
        changed
            .append_note_emission(
                &source,
                EmissionStep::Ornament {
                    hit: EmissionOrdinal::new(0)
                }
            )
            .unwrap(),
        source
    );
    assert_eq!(
        changed.append_note_emission(&grace, delay),
        Err(OccurrenceError::NonCanonicalPath)
    );
    let mut removed = document.candidate();
    removed.patterns[0].notes[0].ornament = None;
    let removed = removed.validate(&assets).unwrap();
    assert_eq!(
        removed.append_note_emission(&grace, delay),
        Err(OccurrenceError::Ornament)
    );
}
