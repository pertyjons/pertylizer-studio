//! Projection of note intervals to frames.
use super::*;

// Conformance adapter only: one captured document supplies every source, binding
// and tempo. This is not a shipping compiler or a composite admission proof.
type ProjectFrameBatch = perty_engine::tempo::projection::PreparedIntervalProjection<
    perty_project::note_intervals::NoteIntervalDisposition,
>;

#[derive(Debug, thiserror::Error)]
pub(super) enum FrameConformanceError {
    #[error("source: {0}")]
    Source(#[from] perty_project::note_intervals::NoteIntervalError),
    #[error("binding: {0}")]
    Binding(#[from] PlacementNoteClockError),
    #[error("unrepresentable absolute song coordinate {0:?}")]
    Coordinate(SignedSongTick),
    #[error("range: {0}")]
    Range(#[from] perty_engine::tempo::projection::InvalidProjectionInterval),
    #[error("tempo: {0}")]
    Tempo(#[from] perty_engine::tempo::TempoError),
    #[error("projection: {0}")]
    Projection(#[from] perty_engine::tempo::projection::IntervalProjectionError),
    #[error("arithmetic environment: {0}")]
    Environment(#[from] perty_script::PortableNoteEvaluationError),
    #[error("tempo segment capacity exceeded")]
    TempoCapacity,
    #[error("unexecuted voice intent on {0:?}")]
    VoiceIntent(Box<perty_project::occurrence::LogicalNoteOccurrence>),
    #[error("invalid note target quantity: {0}")]
    Target(#[from] perty_engine::quantities::QuantityError),
    #[error("invalid note target unit: {0}")]
    Unit(#[from] perty_engine::quantities::UnitError),
}

fn project_frame_batch(
    document: &ProjectDocument,
    requests: &[perty_project::note_intervals::NoteIntervalRequest],
    sample_rate: perty_engine::quantities::SampleRate,
) -> Result<
    (
        Vec<perty_project::note_intervals::NoteIntervalContext>,
        ProjectFrameBatch,
    ),
    FrameConformanceError,
> {
    project_frame_batch_with_payload(document, requests, sample_rate, Ok)
}

pub(super) fn project_frame_batch_with_payload<T>(
    document: &ProjectDocument,
    requests: &[perty_project::note_intervals::NoteIntervalRequest],
    sample_rate: perty_engine::quantities::SampleRate,
    mut payload: impl FnMut(
        perty_project::note_intervals::NoteIntervalDisposition,
    ) -> Result<T, FrameConformanceError>,
) -> Result<
    (
        Vec<perty_project::note_intervals::NoteIntervalContext>,
        perty_engine::tempo::projection::PreparedIntervalProjection<T>,
    ),
    FrameConformanceError,
> {
    use perty_engine::tempo::{
        Bpm, MusicalTick, TempoChange as EngineChange, TempoMap, projection::*,
    };
    use perty_project::note_intervals::NoteIntervalDisposition;
    // Covers map construction as well as querying, including empty source sets.
    perty_script::validate_portable_note_environment()?;
    let segment_capacity = NoteClockSegmentCount::new(32);
    let tempo = &document.data().transport;
    let baseline = usize::from(tempo.tempo_changes.first().map(|c| c.at.as_u64()) != Some(0));
    if tempo
        .tempo_changes
        .len()
        .checked_add(baseline)
        .is_none_or(|n| n > segment_capacity.get())
    {
        return Err(FrameConformanceError::TempoCapacity);
    }
    let mut contexts = Vec::new();
    let mut inputs = Vec::new();
    for &request in requests {
        let prepared =
            document.prepare_note_intervals(request, transform_limits(), segment_capacity)?;
        let binding =
            document.placement_clock_binding(request.placement, request.placement_pass)?;
        let (context, dispositions) = prepared.into_compilation_parts();
        contexts.push(context);
        for disposition in dispositions {
            let input = match &disposition {
                NoteIntervalDisposition::Interval(note) => {
                    let song_tick = |local| {
                        let song = binding.song_tick(local)?;
                        u64::try_from(song.as_i128())
                            .map(MusicalTick::new)
                            .map_err(|_| FrameConformanceError::Coordinate(song))
                    };
                    let interval = ProjectionInterval::new(
                        song_tick(note.start().as_local_tick())?,
                        song_tick(note.end().as_local_tick())?,
                    )?;
                    IntervalProjectionInput::Interval {
                        interval,
                        payload: payload(disposition)?,
                    }
                }
                NoteIntervalDisposition::Suppressed(_) => {
                    IntervalProjectionInput::Omitted(payload(disposition)?)
                }
            };
            inputs.push(input);
        }
    }
    let changes = tempo
        .tempo_changes
        .iter()
        .map(|change| {
            let tick = MusicalTick::new(change.at.as_u64());
            let bpm = Bpm::new(change.bpm.as_f64())?;
            Ok(match change.shape {
                TempoShape::Step => EngineChange::step(tick, bpm),
                TempoShape::LinearPeriod => EngineChange::ramp(tick, bpm),
            })
        })
        .collect::<Result<Vec<_>, perty_engine::tempo::TempoError>>()?;
    let map = TempoMap::new(
        Bpm::new(tempo.default_tempo.as_f64())?,
        &changes,
        sample_rate,
    )?;
    let output = project_intervals(
        map,
        inputs,
        ProjectionLimits {
            inputs: ProjectionInputCount::new(10000),
            work: ProjectionWork::new(100000),
        },
    )?;
    Ok((contexts, output))
}

#[test]
fn sound_frame_projection_rounds_absolute_time_once_and_retains_consumed_context() {
    use perty_engine::{
        quantities::SampleRate,
        tempo::{Bpm, MusicalTick, TempoMap, projection::IntervalProjectionDisposition as Output},
    };
    use perty_project::{note_intervals::*, occurrence::PlacementPass, timeline::Placement};
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(240.0).unwrap();
    candidate.transport.tempo_changes.clear();
    candidate.patterns[0].notes[0].start = ClipTick::new(1);
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(1));
    let Placement::Pattern(placed) = &mut candidate.placements[0] else {
        panic!("pattern")
    };
    placed.start = SongTick::new(1);
    placed.length_override = Some(TickSpan::new(candidate.patterns[0].length.as_u64() * 3));
    let document = candidate.validate(&assets).unwrap();
    let mut request = interval_request(placement, 0, 30, 40);
    for pass in [0, 2] {
        request.placement_pass = PlacementPass::new(pass);
        let source = document
            .prepare_note_intervals(request, transform_limits(), NoteClockSegmentCount::new(32))
            .unwrap();
        let (contexts, output) =
            project_frame_batch(&document, &[request], SampleRate::new(48000.0).unwrap()).unwrap();
        let context = &contexts[0];
        assert_eq!(context.request(), request);
        assert_eq!(context.namespace(), source.namespace());
        assert_eq!(context.source_intent(), source.source_intent());
        assert_eq!(context.work(), source.work());
        assert_eq!(
            context.probability_rejections(),
            source.probability_rejections()
        );
        assert_eq!(context.script_rejections(), source.script_rejections());
        assert_eq!(context.diagnostics(), source.diagnostics());
        assert_eq!(output.dispositions().len(), source.dispositions().len());
        let first = output
            .dispositions()
            .iter()
            .find_map(|d| match d {
                Output::Interval(n)
                    if n.musical_interval().end().as_u64()
                        - n.musical_interval().start().as_u64()
                        == 1 =>
                {
                    Some(n)
                }
                _ => None,
            })
            .unwrap();
        let origin = 1 + pass * document.data().patterns[0].length.as_u64();
        assert_eq!(first.musical_interval().start().as_u64(), origin + 1);
        let expected = TempoMap::new(
            Bpm::new(240.0).unwrap(),
            &[],
            SampleRate::new(48000.0).unwrap(),
        )
        .unwrap();
        assert_eq!(
            first.start(),
            expected.position_of(MusicalTick::new(origin + 1)).unwrap()
        );
        assert_eq!(
            first.end(),
            expected.position_of(MusicalTick::new(origin + 2)).unwrap()
        );
        if pass == 0 {
            // Rounding the two one-tick terms independently would produce 26.
            assert_eq!(first.start().as_u64(), 25);
            assert_eq!(first.end().as_u64(), 38);
        }
        let NoteIntervalDisposition::Interval(musical) = first.payload() else {
            panic!("musical")
        };
        assert_eq!(musical.start().as_local_tick().get(), 1);
        assert_eq!(musical.end().as_local_tick().get(), 2);
        assert_eq!(musical.release(), NoteIntervalRelease::Natural);
    }
}

#[test]
fn sound_projection_uses_one_full_ramp_map_across_multiple_passes_at_three_rates() {
    use perty_engine::{
        quantities::SampleRate,
        tempo::{
            Bpm, MusicalTick, TempoChange as Change, TempoMap,
            projection::IntervalProjectionDisposition as Output,
        },
    };
    use perty_project::{occurrence::PlacementPass, timeline::Placement};
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(137.0).unwrap();
    candidate.transport.tempo_changes = vec![
        TempoChange {
            at: SongTick::new(0),
            bpm: TempoBpm::try_from(71.3).unwrap(),
            shape: TempoShape::LinearPeriod,
        },
        TempoChange {
            at: SongTick::new(2987),
            bpm: TempoBpm::try_from(223.9).unwrap(),
            shape: TempoShape::Step,
        },
        TempoChange {
            at: SongTick::new(4001),
            bpm: TempoBpm::try_from(117.1).unwrap(),
            shape: TempoShape::LinearPeriod,
        },
    ];
    let Placement::Pattern(placed) = &mut candidate.placements[0] else {
        panic!("pattern")
    };
    placed.start = SongTick::new(321);
    placed.length_override = Some(TickSpan::new(candidate.patterns[0].length.as_u64() * 3));
    let document = candidate.validate(&assets).unwrap();
    let mut later = interval_request(placement, 0, 30, 40);
    later.placement_pass = PlacementPass::new(2);
    let earlier = interval_request(placement, 0, 30, 40);
    for hz in [44100.0, 48000.0, 96000.0] {
        let rate = SampleRate::new(hz).unwrap();
        let expected = TempoMap::new(
            Bpm::new(137.0).unwrap(),
            &[
                Change::ramp(MusicalTick::ZERO, Bpm::new(71.3).unwrap()),
                Change::step(MusicalTick::new(2987), Bpm::new(223.9).unwrap()),
                Change::ramp(MusicalTick::new(4001), Bpm::new(117.1).unwrap()),
            ],
            rate,
        )
        .unwrap();
        let (contexts, output) = project_frame_batch(&document, &[later, earlier], rate).unwrap();
        assert_eq!(
            contexts.iter().map(|c| c.request()).collect::<Vec<_>>(),
            [later, earlier]
        );
        assert_eq!(output.sample_rate(), rate);
        assert_eq!(output.tempo_map().segment_count(), expected.segment_count());
        for disposition in output.dispositions() {
            let Output::Interval(note) = disposition else {
                panic!("positive")
            };
            assert_eq!(
                note.start(),
                expected
                    .position_of(note.musical_interval().start())
                    .unwrap()
            );
            assert_eq!(
                note.end(),
                expected.position_of(note.musical_interval().end()).unwrap()
            );
        }
    }
}

#[test]
fn sound_projection_distinguishes_musical_zero_from_frame_collapse_and_keeps_occurrences() {
    use perty_engine::{
        quantities::SampleRate, tempo::projection::IntervalProjectionDisposition as Output,
    };
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.transport.default_tempo = TempoBpm::try_from(1e9).unwrap();
    candidate.transport.tempo_changes.clear();
    candidate.patterns[0].notes[0].duration = Some(TickSpan::new(0));
    let document = candidate.validate(&assets).unwrap();
    let request = interval_request(placement, 0, 30, 40);
    let source = document
        .prepare_note_intervals(request, transform_limits(), NoteClockSegmentCount::new(32))
        .unwrap();
    let (_, output) =
        project_frame_batch(&document, &[request], SampleRate::new(48000.0).unwrap()).unwrap();
    assert_eq!(output.dispositions().len(), source.dispositions().len());
    let mut omitted = 0;
    let mut collapsed = 0;
    for (actual, expected) in output.dispositions().iter().zip(source.dispositions()) {
        let payload = match actual {
            Output::Omitted(note) => {
                omitted += 1;
                note
            }
            Output::Collapsed(note) => {
                collapsed += 1;
                assert_eq!(note.position().as_u64(), 0);
                note.payload()
            }
            Output::Interval(_) => panic!("no positive frame interval"),
        };
        assert_eq!(payload, expected);
        assert_eq!(
            payload.shaped_intent().occurrence(),
            expected.shaped_intent().occurrence()
        );
    }
    assert_eq!((omitted, collapsed), (1, 1));
}

#[test]
fn sound_projection_translates_signed_lead_ins_before_rejecting_negative_song_positions() {
    use perty_engine::{
        quantities::SampleRate, tempo::projection::IntervalProjectionDisposition as Output,
    };
    use perty_project::timeline::Placement;
    let (document, assets, placement) = transform_fixture(vec![]);
    let mut candidate = document.candidate();
    candidate.patterns[0].notes[0].start = ClipTick::new(1);
    candidate.patterns[0].notes[0].ornament = Some(source_ornament());
    let document = candidate.validate(&assets).unwrap();
    let request = interval_request(placement, -10, 30, 40);
    let before = serde_json::to_value(document.candidate()).unwrap();
    assert!(
        matches!(project_frame_batch(&document, &[request], SampleRate::new(48000.0).unwrap()),
        Err(FrameConformanceError::Coordinate(song)) if song.as_i128() < 0)
    );
    assert_eq!(serde_json::to_value(document.candidate()).unwrap(), before);
    let mut candidate = document.candidate();
    let Placement::Pattern(placed) = &mut candidate.placements[0] else {
        panic!("pattern")
    };
    placed.start = SongTick::new(10);
    let document = candidate.validate(&assets).unwrap();
    let (_, output) =
        project_frame_batch(&document, &[request], SampleRate::new(48000.0).unwrap()).unwrap();
    assert!(
        output
            .dispositions()
            .iter()
            .all(|d| matches!(d, Output::Interval(_)))
    );
}
