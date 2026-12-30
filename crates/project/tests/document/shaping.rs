//! Note shaping after scripts.
use super::*;

pub(super) fn shaped(
    document: &ProjectDocument,
    placement: PlacementId,
) -> Result<
    perty_project::note_shaping::PreparedShapedNoteTransforms,
    perty_project::note_shaping::NoteShapeError,
> {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*};
    document.prepare_shaped_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
        transform_limits(),
        NoteClockSegmentCount::new(32),
    )
}

#[test]
fn shaping_runs_after_script_and_preserves_vibrato_glide_identity_and_document() {
    let (document, assets, placement) =
        transform_fixture(vec![script_config("out.vel = note_vel * 0.5\nout.dur = 5")]);
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.velocity = NoteVelocity::new(unit(0.5));
    note.legato = false;
    note.glide = Some(NoteGlide {
        from: GlideFrom::Pitch(MidiNote::A4),
        time: NoteTime::try_from(perty_core::units::Milliseconds::new(30.0).unwrap()).unwrap(),
        interpolation: GlideInterpolation::Continuous,
    });
    note.expression = Some(NoteExpression {
        vibrato: Some(Vibrato {
            depth: PitchOffset::try_from(Semitones::new(1.0).unwrap()).unwrap(),
            rate: ModulationRate::try_from(Hertz::new(6.0).unwrap()).unwrap(),
            delay: NoteTime::try_from(perty_core::units::Milliseconds::new(20.0).unwrap()).unwrap(),
            shape: VibratoShape::Sine,
        }),
        accent: Some(gain(2.0)),
        gate: Some(unit(0.5)),
        ghost: true,
        probability: None,
    });
    let document = candidate.validate(&assets).unwrap();
    let before = serde_json::to_value(document.candidate()).unwrap();
    let input = scripted(&document, placement).unwrap();
    let result = shaped(&document, placement).unwrap();
    assert_eq!(result.notes().len(), input.notes().len());
    for (actual, expected) in result.notes().iter().zip(input.notes()) {
        assert_eq!(actual.input(), expected);
        assert_eq!(actual.occurrence(), expected.occurrence());
        assert_eq!(actual.glide(), expected.glide());
    }
    let first = result
        .notes()
        .iter()
        .find(|n| n.onset().get() == 10)
        .unwrap();
    assert_eq!(first.input().velocity().as_unit(), unit(0.25));
    assert_eq!(first.input().duration(), Some(TickSpan::new(5)));
    assert_eq!(first.velocity().as_velocity().as_unit(), unit(0.2));
    assert_eq!(first.duration().as_optional_span(), Some(TickSpan::new(3)));
    assert_eq!(
        first.vibrato(),
        document.data().patterns[0].notes[0]
            .expression
            .as_ref()
            .unwrap()
            .vibrato
            .as_ref()
    );
    assert_eq!(result, shaped(&document, placement).unwrap());
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}

#[test]
fn shaping_waits_for_both_note_and_pattern_scopes() {
    let (document, assets, placement) =
        transform_fixture(vec![script_config("out.vel = note_vel + 0.2")]);
    let mut candidate = document.candidate();
    let graph = candidate.patterns[0].note_graph.unwrap();
    let note = &mut candidate.patterns[0].notes[0];
    note.note_graph = Some(graph);
    note.velocity = NoteVelocity::new(unit(0.3));
    note.expression = Some(NoteExpression {
        vibrato: None,
        accent: Some(gain(0.5)),
        gate: None,
        ghost: false,
        probability: None,
    });
    let result = shaped(&candidate.validate(&assets).unwrap(), placement).unwrap();
    let note = result
        .notes()
        .iter()
        .find(|n| n.onset().get() == 10)
        .unwrap();
    assert_eq!(note.input().velocity().as_unit(), unit(0.7));
    assert_eq!(note.velocity().as_velocity().as_unit(), unit(0.35));
}

#[test]
fn shaping_gate_preserves_zero_until_cut_and_legato_and_uses_exact_integer_products() {
    for (duration, gate, legato, expected) in [
        (None, 0.0, false, None),
        (Some(0), 0.0, false, Some(0)),
        (Some(0), 1.0, false, Some(0)),
        (Some(3), 0.0, false, Some(1)),
        (Some(3), 0.5, false, Some(2)),
        (Some(5), 0.7, false, Some(3)),
        (Some(15), 0.7, false, Some(10)),
        (Some(5), 0.0, true, Some(5)),
        (Some(0), 0.0, true, Some(0)),
        (Some(u64::MAX), 0.5, false, Some(1_u64 << 63)),
    ] {
        let (document, assets, placement) = transform_fixture(vec![]);
        let mut candidate = document.candidate();
        let note = &mut candidate.patterns[0].notes[0];
        note.start = ClipTick::new(0);
        note.duration = duration.map(TickSpan::new);
        note.legato = legato;
        note.expression = Some(NoteExpression {
            vibrato: None,
            accent: None,
            gate: Some(unit(gate)),
            ghost: false,
            probability: None,
        });
        let result = shaped(&candidate.validate(&assets).unwrap(), placement).unwrap();
        assert_eq!(
            result.notes()[0].duration().as_optional_span(),
            expected.map(TickSpan::new)
        );
    }
}

#[test]
fn shaping_keeps_script_computed_zero_and_equal_onset_sequence() {
    let (document, assets, placement) = transform_fixture(vec![script_config("out.dur = 0")]);
    let mut candidate = document.candidate();
    for note in &mut candidate.patterns[0].notes {
        note.start = ClipTick::new(10);
        note.legato = false;
        note.expression = Some(NoteExpression {
            vibrato: None,
            accent: None,
            gate: Some(UnitValue::MAX),
            ghost: false,
            probability: None,
        });
    }
    candidate.patterns[0].note_order.reverse();
    let document = candidate.validate(&assets).unwrap();
    let input = scripted(&document, placement).unwrap();
    let result = shaped(&document, placement).unwrap();
    assert_eq!(
        result.work().get(),
        input.work().get() + 16 + input.notes().len()
    );
    assert_eq!(
        result
            .notes()
            .iter()
            .map(|n| n.occurrence())
            .collect::<Vec<_>>(),
        input
            .notes()
            .iter()
            .map(|n| n.occurrence())
            .collect::<Vec<_>>()
    );
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.duration().as_optional_span() == Some(TickSpan::new(0)))
    );
}

#[test]
fn shaping_accent_ghost_order_saturates_and_keeps_near_unity_intent() {
    for (accent, ghost, expected) in [
        (2.0, true, 0.8),
        (f32::MAX, true, 1.0),
        (0.0, false, 0.0),
        (
            f32::from_bits(0x3f7f_ffff),
            false,
            f32::from_bits(0x3f7f_ffff),
        ),
    ] {
        let (document, assets, placement) = transform_fixture(vec![]);
        let mut candidate = document.candidate();
        candidate.patterns[0].notes[0].expression = Some(NoteExpression {
            vibrato: None,
            accent: Some(gain(accent)),
            gate: None,
            ghost,
            probability: None,
        });
        let result = shaped(&candidate.validate(&assets).unwrap(), placement).unwrap();
        assert_eq!(
            result.notes()[0].velocity().as_velocity().as_unit(),
            unit(expected)
        );
    }
}

#[test]
fn shaping_work_is_charged_and_budget_failure_leaves_the_document_unchanged() {
    use perty_project::{
        note_generation::GeneratorWindow, note_shaping::NoteShapeError,
        note_transforms::NoteTransformWork, occurrence::*,
    };
    let (document, _, placement) = transform_fixture(vec![]);
    let input = scripted(&document, placement).unwrap();
    let result = shaped(&document, placement).unwrap();
    assert_eq!(
        result.work().get(),
        input.work().get() + 16 + input.notes().len()
    );
    let before = serde_json::to_value(document.candidate()).unwrap();
    let mut limits = transform_limits();
    limits.work = NoteTransformWork::new(result.work().get() - 1);
    assert!(matches!(
        document.prepare_shaped_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
            limits,
            NoteClockSegmentCount::new(32)
        ),
        Err(NoteShapeError::Work { .. })
    ));
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}

#[test]
fn shaping_refuses_changed_fp_mode_even_without_a_script() {
    let (document, _, placement) = transform_fixture(vec![]);
    let expected = shaped(&document, placement).unwrap();
    let guard = denormal::DenormalGuard::new();
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    assert!(matches!(
        shaped(&document, placement),
        Err(perty_project::note_shaping::NoteShapeError::Environment(_))
    ));
    drop(guard);
    assert_eq!(shaped(&document, placement).unwrap(), expected);
}

#[test]
fn shaping_unifies_input_and_scalar_work_failures_at_the_callers_capacity() {
    use perty_project::{
        note_generation::GeneratorWindow, note_shaping::NoteShapeError,
        note_transforms::NoteTransformWork, occurrence::*,
    };
    let source = "out.vel = note_vel";
    let (document, _, placement) = transform_fixture(vec![script_config(source)]);
    let base = scripted(&document, placement).unwrap();
    let complete = shaped(&document, placement).unwrap();
    let node = document.data().note_graphs[0].nodes[0].id;
    for (capacity, cache_failure) in [
        (16 + source.len(), true),
        (16 + base.work().get() - 1, false),
        (complete.work().get() - 1, false),
    ] {
        let mut limits = transform_limits();
        limits.work = NoteTransformWork::new(capacity);
        let error = document
            .prepare_shaped_note_transforms(
                placement,
                PlacementPass::new(0),
                TransportPass::new(0),
                GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
                limits,
                NoteClockSegmentCount::new(32),
            )
            .unwrap_err();
        let NoteShapeError::Work {
            capacity: reported,
            node: failed_node,
        } = error
        else {
            panic!("wrong work error: {error:?}")
        };
        assert_eq!(reported, limits.work);
        if cache_failure {
            assert_eq!(failed_node, Some(node));
        }
    }
}
