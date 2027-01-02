use super::*;
use crate::{
    archive::{self, ArchiveLimits, DecodedArchive},
    assets::CanonicalAssets,
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
    identity::{AllocationHighWater, EdgeId, EntityOrdinal, GraphId, NodeId, NoteId},
    note_grid::{
        ChordSelection, ChromaticInterval, GraphEdgeCapacity, GraphNodeCapacity, NoteGrid,
        NoteGridAnalysisLimits, NoteGridConfig, NoteGridEdge, NoteGridNode, NoteGridOutput,
        NoteInput, NoteSignal, PitchClass, ScaleMask, StrumDirection,
    },
    note_sources::NoteSourceCount,
    note_transforms::{NoteMaterialCount, NoteTransformWork},
    notes::{
        Note, NoteExpression, NoteVelocity, Ornament, OrnamentDynamics, OrnamentHitCount,
        OrnamentPlacement, OrnamentSpacing, TickSpan,
    },
    patterns::ClipLength,
    sampling::UnitValue,
    values::{LinearGain, PitchOffset, ProjectSeed},
};
use perty_core::{
    midi::MidiNote,
    units::{Gain, Semitones},
};

fn test_limits() -> (NoteTransformLimits, NoteClockSegmentCount) {
    (
        NoteTransformLimits {
            graph: NoteGridAnalysisLimits {
                nodes: GraphNodeCapacity::try_from(256).unwrap(),
                edges: GraphEdgeCapacity::try_from(512).unwrap(),
            },
            sources: NoteSourceCount::new(1024),
            material: NoteMaterialCount::new(4096),
            work: NoteTransformWork::new(262_144),
        },
        NoteClockSegmentCount::new(64),
    )
}

fn base_candidate_with_pattern() -> (
    crate::document::ProjectCandidate,
    CanonicalAssets,
    PatternId,
) {
    let source = include_bytes!("../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native archive");
    };
    let mut candidate = document.into_candidate();
    candidate.seed = ProjectSeed::new(42);
    candidate.placements.clear(); // Explicitly unplaced!
    let pattern = &mut candidate.patterns[0];
    pattern.length = ClipLength::try_from(960).unwrap();
    pattern.notes.clear();
    pattern.note_order.clear();
    let pattern_id = pattern.id;
    candidate.editor.note_lanes.clear();
    (candidate, assets, pattern_id)
}

#[test]
fn unplaced_pattern_runs_note_grid_ornaments_expression_and_scripts() {
    let (mut candidate, assets, pattern_id) = base_candidate_with_pattern();
    let high = candidate.allocation.high_water().as_u64();
    let graph_id = GraphId::try_from(high + 1).unwrap();
    let chord_node = NodeId::try_from(high + 2).unwrap();
    let quant_node = NodeId::try_from(high + 3).unwrap();
    let script_node = NodeId::try_from(high + 4).unwrap();
    let edge1 = EdgeId::try_from(high + 5).unwrap();
    let edge2 = EdgeId::try_from(high + 6).unwrap();
    let note_id = NoteId::try_from(high + 7).unwrap();
    candidate.allocation =
        candidate
            .allocation
            .with_high_water(AllocationHighWater::from_committed_ordinal(
                EntityOrdinal::try_from(high + 10).unwrap(),
            ));

    candidate.note_graphs.push(NoteGrid {
        id: graph_id,
        name: "Chord + Quantize + Script".to_owned(),
        description: String::new(),
        color: None,
        nodes: vec![
            NoteGridNode {
                id: chord_node,
                description: String::new(),
                config: NoteGridConfig::Chord {
                    intervals: vec![
                        ChromaticInterval::new(0),
                        ChromaticInterval::new(4),
                        ChromaticInterval::new(7),
                    ],
                    strum: TickSpan::new(0),
                    direction: StrumDirection::Up,
                    selection: ChordSelection::All,
                    mode: crate::note_grid::ChordMode::Chromatic,
                    root: PitchClass::try_from(0).unwrap(),
                    mask: ScaleMask::try_from(0b1010_1011_0101).unwrap(),
                    inversion: crate::note_grid::ChordInversion::ZERO,
                    out_of_range: crate::note_grid::NoteRangePolicy::Clamp,
                },
            },
            NoteGridNode {
                id: quant_node,
                description: String::new(),
                config: NoteGridConfig::ScaleQuantize {
                    root: PitchClass::try_from(0).unwrap(),
                    // C major: C, D, E, F, G, A, B (bits 0,2,4,5,7,9,11)
                    mask: ScaleMask::try_from(0b1010_1011_0101).unwrap(),
                },
            },
            NoteGridNode {
                id: script_node,
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: "out.pitch = note_pitch + 12".to_owned(),
                },
            },
        ],
        edges: vec![
            NoteGridEdge {
                id: edge1,
                from: chord_node,
                to: quant_node,
                signal: NoteSignal::Notes,
                input: NoteInput::Notes,
            },
            NoteGridEdge {
                id: edge2,
                from: quant_node,
                to: script_node,
                signal: NoteSignal::Notes,
                input: NoteInput::Notes,
            },
        ],
        output: NoteGridOutput::Node(script_node),
    });

    let pattern = candidate
        .patterns
        .iter_mut()
        .find(|p| p.id == pattern_id)
        .unwrap();
    pattern.note_graph = Some(graph_id);
    pattern.notes.push(Note {
        id: note_id,
        start: ClipTick::new(120),
        duration: Some(TickSpan::new(200)),
        pitch: MidiNote::new(60).unwrap(),
        velocity: NoteVelocity::new(UnitValue::try_from(0.5).unwrap()),
        legato: false,
        glide: None,
        expression: Some(NoteExpression {
            vibrato: None,
            accent: Some(LinearGain::try_from(Gain::new(1.5).unwrap()).unwrap()),
            gate: Some(UnitValue::try_from(0.5).unwrap()),
            ghost: false,
            probability: None,
        }),
        ornament: Some(Ornament {
            count: OrnamentHitCount::new(2),
            spacing: TickSpan::new(20),
            spacing_curve: OrnamentSpacing::Even,
            dynamics: OrnamentDynamics::Flat,
            placement: OrnamentPlacement::OnBeat,
            pitch_offset: PitchOffset::try_from(Semitones::new(1.0).unwrap()).unwrap(),
            grace_gate: UnitValue::try_from(0.5).unwrap(),
        }),
        note_graph: None,
    });
    pattern.note_order.push(note_id);

    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let snapshot = owner.snapshot();
    let (limits, clock_cap) = test_limits();
    let req = PatternSourceRequest::new(
        pattern_id,
        SongTick::new(0),
        TransportPass::new(0),
        ClipTick::new(0),
        ClipTick::new(960),
        ClipTick::new(960),
    )
    .unwrap();
    let prepared = snapshot
        .prepare_pattern_source(req, limits, clock_cap)
        .unwrap();

    let intervals: Vec<_> = prepared
        .dispositions()
        .iter()
        .filter_map(|d| match d {
            NoteIntervalDisposition::Interval(i) => Some(i),
            NoteIntervalDisposition::Suppressed(_) => None,
        })
        .collect();
    // 2 ornament hits * 3 chord tones = 6 intervals, all unplaced (`placement() == None`).
    assert_eq!(intervals.len(), 6);
    assert!(
        intervals
            .iter()
            .all(|i| i.occurrence().placement().is_none())
    );
    // Main hit (onset 120): C4(60)+{0,4,7} -> quantized C major -> +12 -> {72, 76, 79},
    // velocity shaped by accent 1.5 (0.5 * 1.5 = 0.75), duration gated 0.5 (200 -> 100).
    let main_hits: Vec<_> = intervals
        .iter()
        .filter(|i| i.start().as_local_tick() == LocalNoteTick::new(120))
        .collect();
    assert_eq!(main_hits.len(), 3);
    let main_pitches: Vec<u8> = main_hits.iter().map(|i| i.pitch().as_u8()).collect();
    assert_eq!(main_pitches, vec![72, 76, 79]);
    for hit in &main_hits {
        assert_eq!(hit.end().as_local_tick(), LocalNoteTick::new(220));
        assert!(
            (hit.velocity()
                .as_velocity()
                .as_unit()
                .as_normalized()
                .as_f32()
                - 0.75)
                .abs()
                < 1e-4
        );
    }
}

#[test]
fn pattern_source_request_rejects_invalid_windows_and_missing_pattern() {
    let (candidate, assets, pattern_id) = base_candidate_with_pattern();
    assert!(matches!(
        PatternSourceRequest::new(
            pattern_id,
            SongTick::new(0),
            TransportPass::new(0),
            ClipTick::new(480),
            ClipTick::new(480),
            ClipTick::new(480),
        ),
        Err(PatternSourceError::InvalidWindow { .. })
    ));
    assert!(matches!(
        PatternSourceRequest::new(
            pattern_id,
            SongTick::new(0),
            TransportPass::new(0),
            ClipTick::new(0),
            ClipTick::new(960),
            ClipTick::new(480),
        ),
        Err(PatternSourceError::ReleaseBeforeWindowEnd { .. })
    ));
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let snapshot = owner.snapshot();
    let (limits, clock_cap) = test_limits();
    let missing_id = PatternId::try_from(999_999).unwrap();
    let req = PatternSourceRequest::new(
        missing_id,
        SongTick::new(0),
        TransportPass::new(0),
        ClipTick::new(0),
        ClipTick::new(960),
        ClipTick::new(960),
    )
    .unwrap();
    assert!(matches!(
        snapshot.prepare_pattern_source(req, limits, clock_cap),
        Err(PatternSourceError::Pattern { pattern }) if pattern == missing_id
    ));
}
