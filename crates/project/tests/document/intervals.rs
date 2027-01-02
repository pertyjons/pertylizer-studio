//! Prepared note intervals.
use super::*;

pub(super) fn interval_request(
    placement: PlacementId,
    start: i128,
    end: i128,
    release: i128,
) -> perty_project::note_intervals::NoteIntervalRequest {
    use perty_project::{note_generation::GeneratorWindow, note_intervals::*, occurrence::*};
    NoteIntervalRequest {
        placement,
        placement_pass: PlacementPass::new(0),
        transport_pass: TransportPass::new(0),
        generator_window: GeneratorWindow::new(
            LocalNoteTick::new(-10_000),
            LocalNoteTick::new(10_000),
        )
        .unwrap(),
        scope: NoteIntervalScope::new(
            NoteOnsetSelection::new(LocalNoteTick::new(start), LocalNoteTick::new(end)).unwrap(),
            LocalNoteTick::new(release),
        )
        .unwrap(),
    }
}

#[test]
fn interval_bounds_refuse_reversed_or_incomplete_context_before_source_evaluation() {
    use perty_project::{note_intervals::*, occurrence::LocalNoteTick};
    assert!(matches!(
        NoteOnsetSelection::new(LocalNoteTick::new(2), LocalNoteTick::new(1)),
        Err(NoteIntervalError::ReversedSelection { .. })
    ));
    let onsets = NoteOnsetSelection::new(LocalNoteTick::new(0), LocalNoteTick::new(10)).unwrap();
    assert!(matches!(
        NoteIntervalScope::new(onsets, LocalNoteTick::new(9)),
        Err(NoteIntervalError::ReleaseBeforeSelection { .. })
    ));
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.seed = ProjectSeed::DEFAULT;
    let document = candidate.validate(&assets).unwrap();
    for (start, end) in [(-10_001, 10), (0, 10_001)] {
        assert!(matches!(
            document.prepare_note_intervals(
                interval_request(placement, start, end, end),
                transform_limits(),
                NoteClockSegmentCount::new(32)
            ),
            Err(NoteIntervalError::GeneratorContext { .. })
        ));
    }
}

#[test]
fn intervals_keep_finite_tails_separate_from_selection_and_classify_every_release() {
    use perty_project::note_intervals::*;
    let (document, _, placement) = transform_fixture(vec![]);
    let before = serde_json::to_value(document.candidate()).unwrap();
    let input = shaped(&document, placement).unwrap();
    for (release, first_end, reason) in [
        (30, 30, NoteIntervalRelease::ReleaseBoundary),
        (35, 35, NoteIntervalRelease::Natural),
        (60, 35, NoteIntervalRelease::Natural),
    ] {
        let request = interval_request(placement, 0, 25, release);
        let output = document
            .prepare_note_intervals(request, transform_limits(), NoteClockSegmentCount::new(32))
            .unwrap();
        assert_eq!(output.request(), request);
        assert_eq!(output.namespace(), document.data().allocation.namespace());
        assert_eq!(output.source_intent(), input.source_intent());
        assert_eq!(output.diagnostics(), input.diagnostics());
        assert_eq!(
            output.probability_rejections(),
            input.probability_rejections()
        );
        assert_eq!(output.script_rejections(), input.script_rejections());
        for (actual, expected) in output.dispositions().iter().zip(input.notes()) {
            assert_eq!(actual.shaped_intent(), expected);
            let NoteIntervalDisposition::Interval(actual) = actual else {
                panic!("selected positive note")
            };
            assert_eq!(actual.occurrence(), expected.occurrence());
            assert_eq!(actual.start().as_local_tick(), expected.onset());
            assert_eq!(actual.velocity(), expected.velocity());
            assert_eq!(actual.pitch(), expected.pitch());
            assert_eq!(actual.legato(), expected.legato());
            assert_eq!(actual.glide(), expected.glide());
            assert_eq!(actual.vibrato(), expected.vibrato());
            if actual.start().as_local_tick().get() == 10 {
                assert_eq!(actual.end().as_local_tick().get(), first_end);
                assert_eq!(actual.release(), reason);
            } else {
                assert_eq!(actual.end().as_local_tick().get(), release);
                assert_eq!(actual.release(), NoteIntervalRelease::UntilBoundary);
            }
        }
    }
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}

#[test]
fn intervals_suppress_authored_and_computed_zero_without_joining_same_key_neighbours() {
    use perty_project::note_intervals::*;
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(0));
    candidate.patterns[0].notes[1].start = ClipTick::new(10);
    let document = candidate.validate(&assets).unwrap();
    let input = shaped(&document, placement).unwrap();
    let output = document
        .prepare_note_intervals(
            interval_request(placement, 0, 30, 40),
            transform_limits(),
            NoteClockSegmentCount::new(32),
        )
        .unwrap();
    assert_eq!(output.dispositions().len(), 2);
    for (actual, expected) in output.dispositions().iter().zip(input.notes()) {
        assert_eq!(actual.shaped_intent(), expected);
    }
    let zero = output
        .dispositions()
        .iter()
        .find_map(|d| match d {
            NoteIntervalDisposition::Suppressed(note) => Some(note),
            NoteIntervalDisposition::Interval(_) => None,
        })
        .unwrap();
    assert_eq!(zero.reason(), NoteIntervalSuppression::ZeroDuration);
    let neighbour = output
        .dispositions()
        .iter()
        .find_map(|d| match d {
            NoteIntervalDisposition::Interval(note) => Some(note),
            NoteIntervalDisposition::Suppressed(_) => None,
        })
        .unwrap();
    assert_eq!(neighbour.start().as_local_tick().get(), 10);
    assert_eq!(neighbour.end().as_local_tick().get(), 40);
    assert_eq!(neighbour.release(), NoteIntervalRelease::UntilBoundary);

    let (document, _, placement) = transform_fixture(vec![script_config("out.dur = 0")]);
    let output = document
        .prepare_note_intervals(
            interval_request(placement, 0, 30, 40),
            transform_limits(),
            NoteClockSegmentCount::new(32),
        )
        .unwrap();
    assert!(output.dispositions().iter().all(|d| matches!(d,
        NoteIntervalDisposition::Suppressed(note) if note.reason() == NoteIntervalSuppression::ZeroDuration
    )));
}

#[test]
fn intervals_select_half_open_onsets_without_chasing_negative_graces() {
    use perty_project::note_intervals::*;
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.start = ClipTick::new(1);
    let mut ornament = source_ornament();
    ornament.spacing = TickSpan::new(4);
    ornament.grace_gate = UnitValue::MAX;
    note.ornament = Some(ornament);
    let document = candidate.validate(&assets).unwrap();
    for (start, expected) in [
        (0, vec![(1, 26)]),
        (-4, vec![(-3, 1), (1, 26)]),
        (1, vec![(1, 26)]),
        (15, vec![]),
    ] {
        let output = document
            .prepare_note_intervals(
                interval_request(placement, start, 20, 40),
                transform_limits(),
                NoteClockSegmentCount::new(32),
            )
            .unwrap();
        let actual: Vec<_> = output
            .dispositions()
            .iter()
            .filter_map(|d| match d {
                NoteIntervalDisposition::Interval(n) => Some((
                    n.start().as_local_tick().get(),
                    n.end().as_local_tick().get(),
                )),
                NoteIntervalDisposition::Suppressed(n) => {
                    assert_eq!(n.reason(), NoteIntervalSuppression::OutsideSelection);
                    None
                }
            })
            .collect();
        assert_eq!(actual, expected);
    }
}

#[test]
fn interval_onset_partition_keeps_occurrences_and_releases_with_one_source_context() {
    use perty_project::note_intervals::*;
    let (document, _, placement) = transform_fixture(vec![]);
    let selected = |start, end| {
        document
            .prepare_note_intervals(
                interval_request(placement, start, end, 60),
                transform_limits(),
                NoteClockSegmentCount::new(32),
            )
            .unwrap()
            .dispositions()
            .iter()
            .filter_map(|d| match d {
                NoteIntervalDisposition::Interval(n) => {
                    Some((n.occurrence().clone(), n.start(), n.end(), n.release()))
                }
                NoteIntervalDisposition::Suppressed(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let whole = selected(0, 40);
    let mut parts = selected(0, 15);
    assert_eq!(parts[0].2.as_local_tick().get(), 35);
    parts.extend(selected(15, 40));
    assert_eq!(whole, parts);
}

#[test]
fn empty_interval_selection_keeps_context_and_reports_every_input_disposition() {
    use perty_project::note_intervals::*;
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(0));
    let document = candidate.validate(&assets).unwrap();
    let request = interval_request(placement, 10, 10, 10);
    let output = document
        .prepare_note_intervals(request, transform_limits(), NoteClockSegmentCount::new(32))
        .unwrap();
    assert_eq!(output.request(), request);
    assert_eq!(output.dispositions().len(), 2);
    let reasons: Vec<_> = output
        .dispositions()
        .iter()
        .map(|d| match d {
            NoteIntervalDisposition::Suppressed(n) => n.reason(),
            NoteIntervalDisposition::Interval(_) => panic!("empty selection"),
        })
        .collect();
    assert_eq!(
        reasons,
        [
            NoteIntervalSuppression::ZeroDuration,
            NoteIntervalSuppression::OutsideSelection
        ]
    );
}

#[test]
fn interval_endpoints_keep_full_u64_spans_and_do_not_reapply_expression() {
    use perty_project::note_intervals::*;
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    let note = &mut candidate.patterns[0].notes[0];
    note.start = ClipTick::new(0);
    note.duration = Some(TickSpan::new(u64::MAX));
    note.expression = Some(NoteExpression {
        vibrato: None,
        accent: Some(gain(0.5)),
        gate: Some(UnitValue::MAX),
        ghost: false,
        probability: None,
    });
    let document = candidate.validate(&assets).unwrap();
    let output = document
        .prepare_note_intervals(
            interval_request(placement, 0, 10, i128::from(u64::MAX)),
            transform_limits(),
            NoteClockSegmentCount::new(32),
        )
        .unwrap();
    let NoteIntervalDisposition::Interval(note) = &output.dispositions()[0] else {
        panic!("wide interval")
    };
    assert_eq!(note.end().as_local_tick().get(), i128::from(u64::MAX));
    assert_eq!(note.release(), NoteIntervalRelease::Natural);
    assert_eq!(note.velocity().as_velocity().as_unit(), unit(0.5));
    assert_eq!(
        note.shaped_intent().duration().as_optional_span(),
        Some(TickSpan::new(u64::MAX))
    );
}

#[test]
fn interval_work_includes_suppressions_and_retains_outer_capacity_and_upstream_nodes() {
    use perty_project::{
        note_intervals::*, note_shaping::NoteShapeError, note_transforms::NoteTransformWork,
    };
    let (document, _, placement) = transform_fixture(vec![script_config("out.vel = 0.5")]);
    let request = interval_request(placement, 10, 10, 10);
    let input = shaped(&document, placement).unwrap();
    let output = document
        .prepare_note_intervals(request, transform_limits(), NoteClockSegmentCount::new(32))
        .unwrap();
    assert_eq!(
        output.work().get(),
        input.work().get() + input.notes().len()
    );
    let before = serde_json::to_value(document.candidate()).unwrap();
    for capacity in [0, 16, output.work().get() - 1, output.work().get()] {
        let mut limits = transform_limits();
        limits.work = NoteTransformWork::new(capacity);
        let actual =
            document.prepare_note_intervals(request, limits, NoteClockSegmentCount::new(32));
        if capacity == output.work().get() {
            assert_eq!(actual.unwrap(), output);
        } else {
            let NoteIntervalError::Work {
                capacity: reported,
                node,
            } = actual.unwrap_err()
            else {
                panic!("unified work error")
            };
            assert_eq!(reported, limits.work);
            let upstream = document.prepare_shaped_note_transforms(
                request.placement,
                request.placement_pass,
                request.transport_pass,
                request.generator_window,
                limits,
                NoteClockSegmentCount::new(32),
            );
            if let Err(NoteShapeError::Work { node: expected, .. }) = upstream {
                assert_eq!(node, expected);
            } else {
                assert_eq!(node, None);
            }
        }
    }
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
}
