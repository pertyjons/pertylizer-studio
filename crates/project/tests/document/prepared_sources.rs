//! Prepared note sources and ornaments.
use super::*;

fn prepare_sources(
    document: &ProjectDocument,
    placement: PlacementId,
    capacity: usize,
) -> Result<
    perty_project::note_sources::PreparedNoteSources,
    perty_project::note_sources::NoteSourceError,
> {
    use perty_project::{note_sources::NoteSourceCount, occurrence::*};
    document.prepare_note_sources(
        placement,
        PlacementPass::new(2),
        TransportPass::new(3),
        NoteSourceCount::new(capacity),
    )
}

#[test]
fn prepared_sources_keep_hidden_notes_signed_graces_and_pending_intent() {
    use perty_project::occurrence::NoteOrigin;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.start = ClipTick::new(0);
    note.duration = None;
    note.ornament = Some(source_ornament());
    note.legato = true;
    note.glide = Some(NoteGlide {
        from: GlideFrom::Pitch(MidiNote::A4),
        time: NoteTime::try_from(perty_core::units::Milliseconds::new(30.0).unwrap()).unwrap(),
        interpolation: GlideInterpolation::Continuous,
    });
    note.expression = Some(NoteExpression {
        vibrato: None,
        accent: None,
        gate: None,
        ghost: true,
        probability: Some(unit(0.0)),
    });
    let id = note.id;
    let document = candidate.validate(&assets).unwrap();
    let sources = prepare_sources(&document, placement, 6).unwrap();
    assert_eq!(sources.raw().len(), 2);
    assert_eq!(sources.ornamented().len(), 4);
    let raw = sources
        .raw()
        .iter()
        .find(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
        .unwrap();
    assert_eq!(raw.duration(), None);
    assert!(raw.legato() && raw.glide().is_some() && raw.expression().is_some());
    let graces = &sources.ornamented()[..2];
    assert_eq!(
        graces.iter().map(|n| n.onset().get()).collect::<Vec<_>>(),
        [-4, -2]
    );
    for grace in graces {
        assert_eq!(grace.duration(), Some(TickSpan::new(1)));
        assert_eq!(grace.pitch().as_u8(), raw.pitch().as_u8() + 7);
        assert!(!grace.legato());
        assert!(grace.glide().is_none() && grace.expression().is_none());
        assert_eq!(grace.note_graph(), raw.note_graph());
        assert_ne!(grace.occurrence(), raw.occurrence());
    }
    let main = &sources.ornamented()[2];
    assert_eq!(main, raw);
    // Probability zero and a bound graph are retained intent, not executed here.
    assert!(main.expression().unwrap().probability.is_some());
    assert!(main.note_graph().is_some());
    // The other note starts beyond the current pattern length and is still available.
    assert!(
        sources.ornamented()[3].onset().get()
            >= i128::from(document.data().patterns[0].length.as_u64())
    );
}

#[test]
fn prepared_sources_use_authored_tie_order_and_ignore_storage_order() {
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.start = ClipTick::new(0);
    }
    candidate.patterns[0].note_order.reverse();
    let order = candidate.patterns[0].note_order.clone();
    let document = candidate.validate(&assets).unwrap();
    let sources = prepare_sources(&document, placement, 4).unwrap();
    use perty_project::occurrence::NoteOrigin;
    assert_eq!(
        sources
            .raw()
            .iter()
            .map(|n| n.occurrence().origin())
            .collect::<Vec<_>>(),
        order
            .iter()
            .map(|id| NoteOrigin::Authored(*id))
            .collect::<Vec<_>>()
    );
    assert_eq!(sources.raw(), sources.ornamented());
    let mut reordered = document.candidate();
    reordered.patterns[0].notes.reverse();
    reordered.note_graphs[0].nodes.reverse();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(sources, prepare_sources(&reordered, placement, 4).unwrap());
    // An authored tie-order edit changes ordering, never the notes' logical names.
    let mut edited = document.candidate();
    edited.patterns[0].note_order.reverse();
    let edited = prepare_sources(&edited.validate(&assets).unwrap(), placement, 4).unwrap();
    assert_eq!(sources.raw()[0].occurrence(), edited.raw()[1].occurrence());
}

#[test]
fn source_budget_and_hit_ceiling_refuse_without_mutating_or_truncating() {
    use perty_project::note_sources::*;
    let (document, assets, placement) = occurrence_fixture();
    let original = serde_json::to_vec(&document.candidate()).unwrap();
    assert_eq!(
        prepare_sources(&document, placement, 3),
        Err(NoteSourceError::Capacity {
            required: NoteSourceCount::new(4),
            capacity: NoteSourceCount::new(3),
        })
    );
    assert_eq!(serde_json::to_vec(&document.candidate()).unwrap(), original);
    assert!(prepare_sources(&document, placement, 4).is_ok());
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    let id = note.id;
    let mut ornament = source_ornament();
    ornament.count = OrnamentHitCount::new(65);
    note.ornament = Some(ornament);
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        prepare_sources(&document, placement, 1000),
        Err(NoteSourceError::OrnamentCapacity {
            note: id,
            requested: OrnamentHitCount::new(65),
            maximum: MAX_SOURCE_ORNAMENT_HITS,
        })
    );
    assert_eq!(
        document.data().patterns[0].notes[0]
            .ornament
            .as_ref()
            .unwrap()
            .count
            .as_u32(),
        65
    );
}

#[test]
fn large_ornament_spans_and_binary32_gate_products_keep_integer_precision() {
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.start = ClipTick::new(0);
    let id = note.id;
    let mut ornament = source_ornament();
    ornament.count = OrnamentHitCount::new(4);
    let spacing = u64::MAX / 3;
    ornament.spacing = TickSpan::new(spacing);
    note.ornament = Some(ornament);
    let document = candidate.validate(&assets).unwrap();
    let sources = prepare_sources(&document, placement, 7).unwrap();
    use perty_project::occurrence::NoteOrigin;
    let hits: Vec<_> = sources
        .ornamented()
        .iter()
        .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
        .collect();
    assert_eq!(
        hits.iter().map(|n| n.onset().get()).collect::<Vec<_>>(),
        [
            -i128::from(u64::MAX),
            -2 * i128::from(spacing),
            -i128::from(spacing),
            0
        ]
    );
    assert_eq!(hits[0].duration(), Some(TickSpan::new(spacing / 2)));
    assert_eq!(hits[1].duration(), Some(TickSpan::new(spacing / 2)));
}

#[test]
fn ornament_noops_zero_spacing_curves_and_main_positions_are_explicit() {
    let (document, assets, placement) = occurrence_fixture();
    let baseline = prepare_sources(&document, placement, 4).unwrap();
    for count in [0, 1] {
        let mut candidate = document.candidate();
        let mut ornament = source_ornament();
        ornament.count = OrnamentHitCount::new(count);
        candidate.patterns[0].notes[0].ornament = Some(ornament);
        let prepared =
            prepare_sources(&candidate.validate(&assets).unwrap(), placement, 4).unwrap();
        assert_eq!(prepared, baseline);
    }
    for curve in [
        OrnamentSpacing::Even,
        OrnamentSpacing::Accelerate,
        OrnamentSpacing::Decelerate,
    ] {
        for count in [2, 3, 64] {
            for mode in [OrnamentPlacement::LeadIn, OrnamentPlacement::OnBeat] {
                let mut candidate = document.candidate();
                let note = &mut candidate.patterns[0].notes[0];
                note.start = ClipTick::new(100);
                note.duration = Some(TickSpan::new(0));
                let id = note.id;
                let mut ornament = source_ornament();
                ornament.count = OrnamentHitCount::new(count);
                ornament.spacing = TickSpan::new(0);
                ornament.spacing_curve = curve;
                ornament.placement = mode;
                ornament.grace_gate = UnitValue::MIN;
                note.ornament = Some(ornament);
                let prepared =
                    prepare_sources(&candidate.validate(&assets).unwrap(), placement, 67).unwrap();
                use perty_project::occurrence::NoteOrigin;
                let hits: Vec<_> = prepared
                    .ornamented()
                    .iter()
                    .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
                    .collect();
                assert_eq!(hits.len(), count as usize);
                assert!(
                    hits.windows(2)
                        .all(|pair| pair[1].onset().get() == pair[0].onset().get() + 1)
                );
                let main = hits
                    .iter()
                    .find(|n| n.occurrence().path().is_empty())
                    .unwrap();
                assert_eq!(main.onset().get(), 100);
                assert_eq!(main.duration(), Some(TickSpan::new(0)));
                assert!(
                    hits.iter()
                        .filter(|n| !n.occurrence().path().is_empty())
                        .all(|n| n.duration() == Some(TickSpan::new(1)))
                );
            }
        }
    }
}

#[test]
fn out_of_range_grace_pitch_refuses_instead_of_dropping_a_hit() {
    use perty_project::note_sources::NoteSourceError;
    let (document, assets, placement) = occurrence_fixture();
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    let id = note.id;
    note.pitch = MidiNote::MAX;
    note.ornament = Some(source_ornament());
    let document = candidate.validate(&assets).unwrap();
    assert_eq!(
        prepare_sources(&document, placement, 6),
        Err(NoteSourceError::GracePitch { note: id })
    );
}

#[test]
fn ornament_curves_have_distinct_exact_tie_rounding() {
    let (document, assets, placement) = occurrence_fixture();
    for (curve, expected) in [
        (OrnamentSpacing::Even, [0, 10, 20, 30, 40]),
        (OrnamentSpacing::Accelerate, [0, 18, 30, 38, 40]),
        (OrnamentSpacing::Decelerate, [0, 3, 10, 23, 40]),
    ] {
        let mut candidate = document.candidate();
        let note = &mut candidate.patterns[0].notes[0];
        note.start = ClipTick::new(0);
        let id = note.id;
        let mut ornament = source_ornament();
        ornament.count = OrnamentHitCount::new(5);
        ornament.spacing = TickSpan::new(10);
        ornament.spacing_curve = curve;
        ornament.placement = OrnamentPlacement::OnBeat;
        note.ornament = Some(ornament);
        let sources = prepare_sources(&candidate.validate(&assets).unwrap(), placement, 8).unwrap();
        use perty_project::occurrence::NoteOrigin;
        assert_eq!(
            sources
                .ornamented()
                .iter()
                .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
                .map(|n| n.onset().get())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn grace_gate_extremes_and_subnormal_values_have_exact_duration_laws() {
    let (document, assets, placement) = occurrence_fixture();
    for (gate, duration) in [
        (1.0, u64::MAX),
        (0.5, u64::MAX / 2),
        (0.0, 1),
        (f32::from_bits(1), 1),
    ] {
        let mut candidate = document.candidate();
        let note = &mut candidate.patterns[0].notes[0];
        note.start = ClipTick::new(0);
        let mut ornament = source_ornament();
        ornament.count = OrnamentHitCount::new(2);
        ornament.spacing = TickSpan::new(u64::MAX);
        ornament.grace_gate = unit(gate);
        note.ornament = Some(ornament);
        let sources = prepare_sources(&candidate.validate(&assets).unwrap(), placement, 5).unwrap();
        assert_eq!(
            sources.ornamented()[0].duration(),
            Some(TickSpan::new(duration))
        );
    }
}

#[test]
fn ornament_dynamics_and_fractional_grace_offsets_have_declared_source_laws() {
    let (document, assets, placement) = occurrence_fixture();
    for dynamics in [OrnamentDynamics::Crescendo, OrnamentDynamics::Decrescendo] {
        for (offset, midi) in [(0.49, 60), (0.5, 61), (-0.5, 59)] {
            let mut candidate = document.candidate();
            let note = &mut candidate.patterns[0].notes[0];
            note.pitch = MidiNote::C4;
            note.velocity = NoteVelocity::new(UnitValue::MAX);
            let id = note.id;
            let mut ornament = source_ornament();
            ornament.dynamics = dynamics;
            ornament.pitch_offset = PitchOffset::try_from(Semitones::new(offset).unwrap()).unwrap();
            note.ornament = Some(ornament);
            let sources =
                prepare_sources(&candidate.validate(&assets).unwrap(), placement, 6).unwrap();
            use perty_project::occurrence::NoteOrigin;
            let hits: Vec<_> = sources
                .ornamented()
                .iter()
                .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
                .collect();
            assert_eq!(hits[0].pitch().as_u8(), midi);
            assert_eq!(hits[1].pitch().as_u8(), midi);
            assert_eq!(hits[2].pitch(), MidiNote::C4);
            let levels: Vec<_> = hits
                .iter()
                .map(|n| n.velocity().as_unit().as_normalized().as_f32())
                .collect();
            let expected = if dynamics == OrnamentDynamics::Crescendo {
                [0.35, 0.675, 1.0]
            } else {
                [1.0, 0.675, 0.35]
            };
            assert!(
                levels
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (*a - b).abs() < 1.0e-6)
            );
        }
    }
}

#[test]
fn authored_hits_are_the_ones_that_playback_prepares() {
    use perty_project::{
        note_sources::{MAX_SOURCE_ORNAMENT_HITS, OrnamentError},
        occurrence::NoteOrigin,
    };
    let (document, assets, placement) = occurrence_fixture();
    let id = document.data().patterns[0].notes[0].id;
    for spacing_curve in [
        OrnamentSpacing::Even,
        OrnamentSpacing::Accelerate,
        OrnamentSpacing::Decelerate,
    ] {
        for dynamics in [
            OrnamentDynamics::Flat,
            OrnamentDynamics::Crescendo,
            OrnamentDynamics::Decrescendo,
        ] {
            for mark in [OrnamentPlacement::LeadIn, OrnamentPlacement::OnBeat] {
                for count in [0, 1, 2, 7, 64] {
                    let mut candidate = document.candidate();
                    let note = &mut candidate.patterns[0].notes[0];
                    note.ornament = Some(Ornament {
                        count: OrnamentHitCount::new(count),
                        spacing: TickSpan::new(30),
                        spacing_curve,
                        dynamics,
                        placement: mark,
                        ..source_ornament()
                    });
                    let ornament = note.ornament.clone().unwrap();
                    let hits = ornament
                        .hits(note.start, note.duration, note.pitch, note.velocity)
                        .unwrap();
                    assert_eq!(hits.iter().filter(|hit| hit.is_main()).count(), 1);
                    let document = candidate.validate(&assets).unwrap();
                    let sources = prepare_sources(&document, placement, 100).unwrap();
                    let prepared: Vec<_> = sources
                        .ornamented()
                        .iter()
                        .filter(|n| n.occurrence().origin() == NoteOrigin::Authored(id))
                        .map(|n| (n.onset(), n.duration(), n.pitch(), n.velocity()))
                        .collect();
                    let hits: Vec<_> = hits
                        .iter()
                        .map(|n| (n.onset(), n.duration(), n.pitch(), n.velocity()))
                        .collect();
                    assert_eq!(hits, prepared);
                }
            }
        }
    }
    let note = &document.data().patterns[0].notes[0];
    let hits =
        |ornament: Ornament, pitch| ornament.hits(note.start, note.duration, pitch, note.velocity);
    let many = Ornament {
        count: OrnamentHitCount::new(65),
        ..source_ornament()
    };
    assert_eq!(
        hits(many, note.pitch),
        Err(OrnamentError::Count {
            requested: OrnamentHitCount::new(65),
            maximum: MAX_SOURCE_ORNAMENT_HITS,
        })
    );
    let high = Ornament {
        pitch_offset: PitchOffset::try_from(perty_core::units::Semitones::new(12.).unwrap())
            .unwrap(),
        ..source_ornament()
    };
    assert!(hits(high.clone(), MidiNote::new(115).unwrap()).is_ok());
    assert_eq!(
        hits(high, MidiNote::new(116).unwrap()),
        Err(OrnamentError::Pitch)
    );
    let long = Ornament {
        spacing: TickSpan::new(u64::MAX),
        count: OrnamentHitCount::new(3),
        ..source_ornament()
    };
    assert_eq!(hits(long, note.pitch), Err(OrnamentError::Arithmetic));
}
