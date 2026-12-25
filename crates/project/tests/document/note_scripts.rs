//! Scripted note transforms.
use super::*;

pub(super) fn script_config(source: &str) -> perty_project::note_grid::NoteGridConfig {
    perty_project::note_grid::NoteGridConfig::Script {
        source: source.to_owned(),
    }
}
pub(super) fn scripted(
    document: &ProjectDocument,
    placement: PlacementId,
) -> Result<
    perty_project::note_transforms::PreparedScriptedNoteTransforms,
    perty_project::note_transforms::ScriptedNoteTransformError,
> {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*};
    document.prepare_scripted_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
        transform_limits(),
        NoteClockSegmentCount::new(32),
    )
}

#[test]
fn script_preserves_exact_unwritten_wide_fields_occurrences_and_metadata() {
    let (document, assets, placement) = transform_fixture(vec![script_config("out.gate = 1")]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(u64::MAX - 100);
    candidate.patterns[0].notes[1].start = ClipTick::new(0);
    candidate.patterns[0].notes[1].duration = Some(TickSpan::new(u64::MAX));
    candidate.patterns[0].notes[0].legato = true;
    let document = candidate.validate(&assets).unwrap();
    let actual = scripted(&document, placement).unwrap();
    let mut baseline = document.candidate();
    baseline.note_graphs[0].output = perty_project::note_grid::NoteGridOutput::Source;
    let baseline = baseline.validate(&assets).unwrap();
    let expected = arpeggiate(&baseline, placement, 0, 10_000).unwrap();
    assert_eq!(actual.notes(), expected.notes());
    assert!(
        actual
            .notes()
            .iter()
            .any(|n| n.duration() == Some(TickSpan::new(u64::MAX)))
    );
}

#[test]
fn script_outputs_apply_two_roundings_and_keep_no_duration_gate_semantics() {
    let (document, _, placement) = transform_fixture(vec![script_config(
        "out.pitch = 127.5\nout.vel = 0.25\nout.dur = 2.5\nout.gate = 0.5",
    )]);
    let result = scripted(&document, placement).unwrap();
    assert!(!result.notes().is_empty());
    for note in result.notes() {
        assert_eq!(note.pitch(), MidiNote::new(127).unwrap());
        assert_eq!(note.velocity().as_unit(), unit(0.25));
        assert_eq!(note.duration(), Some(TickSpan::new(2)));
    }
    let (document, _, placement) =
        transform_fixture(vec![script_config("out.dur = -1\nout.gate = 0")]);
    assert!(
        scripted(&document, placement)
            .unwrap()
            .notes()
            .iter()
            .all(|n| n.duration().is_none())
    );
}

#[test]
fn script_sentinels_and_nonfinite_sanitization_are_explicit() {
    let (document, _, placement) = transform_fixture(vec![script_config("out.vel = -1")]);
    let result = scripted(&document, placement).unwrap();
    assert!(result.notes().is_empty());
    assert!(result.script_rejections().get() > 0);
    assert_eq!(result.probability_rejections().get(), 0);
    let (document, _, placement) =
        transform_fixture(vec![script_config("out.vel = -0.0\nout.dur = -0.0")]);
    let result = scripted(&document, placement).unwrap();
    assert!(result.notes().iter().all(
        |n| n.velocity().as_unit() == UnitValue::MIN && n.duration() == Some(TickSpan::new(0))
    ));
    let (document, _, placement) = transform_fixture(vec![script_config(
        "out.vel = -exp(1000)\nout.pitch = exp(1000)\nout.dur = exp(1000)\nout.gate = exp(1000)",
    )]);
    let result = scripted(&document, placement).unwrap();
    assert!(!result.notes().is_empty());
    assert_eq!(result.script_rejections().get(), 0);
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.pitch() == MidiNote::new(0).unwrap()
                && n.velocity().as_unit() == UnitValue::MIN
                && n.duration() == Some(TickSpan::new(0)))
    );
}

#[test]
fn invalid_active_scripts_refuse_before_empty_or_probability_rejected_execution() {
    use perty_project::{
        note_script::NoteScriptError, note_transforms::ScriptedNoteTransformError,
    };
    let (document, assets, placement) = transform_fixture(vec![
        transform_config(r#"{"probability_gate":{"probability":0.0,"seed":"0"}}"#),
        script_config("out.pitch = missing"),
    ]);
    let graph = document.data().note_graphs[0].id;
    let node = document.data().note_graphs[0].nodes[1].id;
    assert!(
        matches!(scripted(&document, placement), Err(ScriptedNoteTransformError::Script { graph: g, node: n, cause: NoteScriptError::Compilation { diagnostics } }) if g == graph && n == node && !diagnostics.is_empty())
    );
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    candidate.editor.note_lanes.clear();
    let empty = candidate.validate(&assets).unwrap();
    assert!(matches!(
        scripted(&empty, placement),
        Err(ScriptedNoteTransformError::Script {
            cause: NoteScriptError::Compilation { .. },
            ..
        })
    ));
}

#[test]
fn inactive_scripts_remain_editable_and_legacy_entry_points_keep_refusing_active_scripts() {
    let (document, assets, placement) =
        transform_fixture(vec![script_config("out.pitch = missing")]);
    assert!(matches!(
        arpeggiate(&document, placement, 0, 100),
        Err(
            perty_project::note_transforms::ArpeggiatedNoteTransformError::Transform(
                perty_project::note_transforms::NoteTransformError::Unsupported { .. }
            )
        )
    ));
    let mut candidate = document.candidate();
    candidate.note_graphs[0].output = perty_project::note_grid::NoteGridOutput::Source;
    assert!(
        !scripted(&candidate.validate(&assets).unwrap(), placement)
            .unwrap()
            .notes()
            .is_empty()
    );
}

#[test]
fn script_warnings_are_retained_with_graph_node_and_source_span() {
    let (document, _, placement) =
        transform_fixture(vec![script_config("arr t = [1, 2]\nout.pitch = t[99]")]);
    let result = scripted(&document, placement).unwrap();
    assert_eq!(result.diagnostics().len(), 1);
    let warning = &result.diagnostics()[0];
    assert_eq!(warning.graph, document.data().note_graphs[0].id);
    assert_eq!(warning.node, document.data().note_graphs[0].nodes[0].id);
    assert_eq!(warning.diagnostic.severity, perty_script::Severity::Warning);
    assert!(warning.diagnostic.span.end > warning.diagnostic.span.start);
}

#[test]
fn script_reads_incoming_tick_fields_and_unwired_controls_without_device_context() {
    let (document, _, placement) = transform_fixture(vec![script_config(
        "out.pitch = tick\nout.vel = in1 + in2 + in3 + in4\nout.dur = note_dur",
    )]);
    let result = scripted(&document, placement).unwrap();
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.pitch() == MidiNote::new(10).unwrap())
    );
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.pitch() == MidiNote::new(20).unwrap())
    );
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.velocity().as_unit() == UnitValue::MIN)
    );
    assert!(result.notes().iter().any(|n| n.duration().is_none()));
}

#[test]
fn script_random_is_repeatable_host_qualified_and_rerolls_transport_passes() {
    use perty_project::{note_generation::GeneratorWindow, occurrence::*};
    let (document, assets, placement) =
        transform_fixture(vec![script_config("out.vel = rand(0, 1)")]);
    let first = scripted(&document, placement).unwrap();
    assert_eq!(first, scripted(&document, placement).unwrap());
    let repeated = document
        .prepare_scripted_note_transforms(
            placement,
            PlacementPass::new(0),
            TransportPass::new(1),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
            transform_limits(),
            NoteClockSegmentCount::new(32),
        )
        .unwrap();
    assert_ne!(first.notes()[0].velocity(), repeated.notes()[0].velocity());
    let mut candidate = document.candidate();
    candidate.patterns[0].notes.reverse();
    let reordered = scripted(&candidate.validate(&assets).unwrap(), placement).unwrap();
    let by_occurrence =
        |result: &perty_project::note_transforms::PreparedScriptedNoteTransforms| {
            result
                .notes()
                .iter()
                .map(|n| (n.occurrence().clone(), n.velocity()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
    assert_eq!(by_occurrence(&first), by_occurrence(&reordered));
}

#[test]
fn script_binds_all_four_wired_scalar_ports_and_refuses_invalid_control_evaluators() {
    use perty_project::note_grid::*;
    let (document, assets, placement) = transform_fixture(vec![script_config(
        "out.pitch = in1*10 + in2*20 + in3*30 + in4*40",
    )]);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut candidate.note_graphs[0];
    let target = graph.nodes[0].id;
    for (i, level) in [0.1, 0.2, 0.3, 0.4].into_iter().enumerate() {
        graph.nodes[i + 1].config = NoteGridConfig::StepLfo {
            steps: vec![unit(level)],
            step_length: TickSpan::new(10),
        };
        graph.edges.push(NoteGridEdge {
            id: mint(&mut batch),
            from: graph.nodes[i + 1].id,
            to: target,
            signal: NoteSignal::Value,
            input: NoteInput::Control(port(&format!("in{}", i + 1))),
        });
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let result = scripted(&document, placement).unwrap();
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.pitch() == MidiNote::new(30).unwrap())
    );
    let mut candidate = document.candidate();
    candidate.note_graphs[0].nodes[4].config = NoteGridConfig::StepLfo {
        steps: vec![unit(0.4); 65],
        step_length: TickSpan::new(10),
    };
    let document = candidate.validate(&assets).unwrap();
    assert!(matches!(
        scripted(&document, placement),
        Err(
            perty_project::note_transforms::ScriptedNoteTransformError::Script {
                cause: perty_project::note_script::NoteScriptError::Control(_),
                ..
            }
        )
    ));
}

#[test]
fn script_control_sampling_uses_actual_incoming_onsets_and_preserves_chord_occurrences() {
    use perty_project::note_grid::*;
    let (document, assets, placement) = transform_fixture(vec![
        transform_config(
            r#"{"chord":{"selection":"all","intervals":[0,7],"strum":0,"direction":"up"}}"#,
        ),
        script_config("out.pitch = 60 + in4*12"),
    ]);
    let mut candidate = document.candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let graph = &mut candidate.note_graphs[0];
    graph.nodes[7].config = NoteGridConfig::StepLfo {
        steps: vec![UnitValue::MIN, UnitValue::MAX],
        step_length: TickSpan::new(10),
    };
    graph.edges.push(NoteGridEdge {
        id: mint(&mut batch),
        from: graph.nodes[7].id,
        to: graph.nodes[1].id,
        signal: NoteSignal::Value,
        input: NoteInput::Control(port("in4")),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let document = candidate.validate(&assets).unwrap();
    let result = scripted(&document, placement).unwrap();
    for note in result.notes() {
        assert_eq!(
            note.pitch(),
            MidiNote::new(if note.onset().get() == 10 { 72 } else { 60 }).unwrap()
        );
        assert_eq!(note.occurrence().path().len(), 1);
    }
}

#[test]
fn script_weight_charges_the_complete_scale_snap_table_and_refuses_partial_material() {
    use perty_project::{note_generation::GeneratorWindow, note_transforms::*, occurrence::*};
    let long = format!(
        "arr t = [{}]\nout.pitch = scale_snap(note_pitch, t)",
        vec!["0"; 256].join(",")
    );
    let mut short = "arr t = [0]\nout.pitch = scale_snap(note_pitch, t)".to_owned();
    short.extend(std::iter::repeat_n(' ', long.len() - short.len()));
    let (small, _, p_small) = transform_fixture(vec![script_config(&short)]);
    let (large, _, p_large) = transform_fixture(vec![script_config(&long)]);
    let small_result = scripted(&small, p_small).unwrap();
    let result = scripted(&large, p_large).unwrap();
    assert_eq!(
        result.work().get() - small_result.work().get(),
        3 * 255 * result.notes().len()
    );
    let mut limits = transform_limits();
    limits.work = NoteTransformWork::new(result.work().get() - 1);
    assert!(matches!(
        large.prepare_scripted_note_transforms(
            p_large,
            PlacementPass::new(0),
            TransportPass::new(0),
            GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(10_000)).unwrap(),
            limits,
            NoteClockSegmentCount::new(32)
        ),
        Err(ScriptedNoteTransformError::Transform(
            NoteTransformError::Work { .. }
        ))
    ));
}

#[test]
fn script_uses_negative_ornament_onsets_and_fixed_implicit_clock_bindings() {
    let (document, assets, placement) =
        transform_fixture(vec![script_config("out.vel = tick < 0 ? 0.2 : 0.8")]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(1);
    candidate.patterns[0].notes[0].ornament = Some(source_ornament());
    let document = candidate.validate(&assets).unwrap();
    let result = scripted(&document, placement).unwrap();
    assert!(result.notes().iter().any(|n| n.onset().get() < 0));
    for note in result.notes() {
        assert_eq!(
            note.velocity().as_unit(),
            unit(if note.onset().get() < 0 { 0.2 } else { 0.8 })
        );
    }
    let (document, _, placement) = transform_fixture(vec![script_config(
        "out.vel = lag(note_vel, note_pitch * 0.0001)",
    )]);
    let result = scripted(&document, placement).unwrap();
    assert!(
        result
            .notes()
            .iter()
            .all(|n| n.velocity().as_unit().as_normalized().as_f32() > 0.0
                && n.velocity().as_unit().as_normalized().as_f32() < 1.0)
    );
}

#[test]
fn scripted_errors_report_execution_and_preparation_failures_without_nested_aliases() {
    use perty_project::{
        note_arpeggiator::ArpeggiatorError, note_transforms::ScriptedNoteTransformError,
    };
    let (document, _, placement) = arp_fixture(vec![
        arp_config("up", json!({"milli_hertz":u32::MAX})),
        script_config("out.vel = 0.5"),
    ]);
    assert!(matches!(
        scripted(&document, placement),
        Err(ScriptedNoteTransformError::Arpeggiator {
            cause: ArpeggiatorError::Collision { .. },
            ..
        })
    ));
    let (document, assets, placement) = transform_fixture(vec![script_config("out.vel = 0.5")]);
    let mut candidate = document.candidate();
    candidate.seed = None;
    let document = candidate.validate(&assets).unwrap();
    assert!(matches!(
        scripted(&document, placement),
        Err(ScriptedNoteTransformError::MissingProjectSeed)
    ));
}

#[test]
fn script_implicit_beat_uses_the_incoming_local_tick_and_resets_pulse_state_per_event() {
    let (document, assets, placement) = arp_fixture(vec![script_config("out.vel = pulse(2)")]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(10);
    candidate.patterns[0].notes[1].start = ClipTick::new(20);
    candidate.patterns[0].notes[2].start = ClipTick::new(1000);
    let document = candidate.validate(&assets).unwrap();
    let result = scripted(&document, placement).unwrap();
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.onset().get() == 10 && n.velocity().as_unit() == UnitValue::MAX)
    );
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.onset().get() == 20 && n.velocity().as_unit() == UnitValue::MAX)
    );
    assert!(
        result
            .notes()
            .iter()
            .any(|n| n.onset().get() == 1000 && n.velocity().as_unit() == UnitValue::MIN)
    );
}
