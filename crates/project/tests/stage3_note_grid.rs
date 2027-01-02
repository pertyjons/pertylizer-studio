//! Stage 3B integration tests: Transpose, NoteFilter, VelocityMapper, NoteLength,
//! and extended Chord (diatonic scale degrees, inversions, out-of-range policies).
#[path = "support/note_rack.rs"]
mod note_rack;
#[path = "support/note_rack_fixture.rs"]
mod note_rack_fixture;

use perty_core::midi::MidiNote;
use perty_project::{
    note_grid::*,
    note_sources::{NoteSourceCount, NoteSourceRecord},
    note_transforms::{
        NoteMaterialCount, NoteTransformLimits, NoteTransformWork, PreparedNoteTransforms,
    },
    notes::{NoteVelocity, TickSpan},
    occurrence::{EmissionRole, EmissionStep, PlacementPass, TransportPass},
    sampling::UnitValue,
};
use serde_json::json;

fn limits() -> NoteTransformLimits {
    NoteTransformLimits {
        graph: NoteGridAnalysisLimits {
            nodes: 128.try_into().unwrap(),
            edges: 128.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(128),
        material: NoteMaterialCount::new(256),
        work: NoteTransformWork::new(4096),
    }
}

fn run_single(
    pitch: u8,
    velocity: f32,
    duration: Option<u64>,
    configs: Vec<NoteGridConfig>,
) -> PreparedNoteTransforms {
    let (mut candidate, assets) = note_rack_fixture::fixture();
    let note = &mut candidate.patterns[0].notes[0];
    note.pitch = MidiNote::new(pitch).unwrap();
    note.velocity = NoteVelocity::new(UnitValue::try_from(velocity).unwrap());
    note.duration = duration.map(TickSpan::new);
    note_rack::bind(&mut candidate, configs);
    let doc = candidate.validate(&assets).unwrap();
    doc.prepare_note_transforms(
        doc.data().placements[0].id(),
        PlacementPass::new(0),
        TransportPass::new(0),
        limits(),
    )
    .unwrap()
}

fn pitches(notes: &[NoteSourceRecord]) -> Vec<u8> {
    notes.iter().map(|n| n.pitch().as_u8()).collect()
}

#[test]
fn transpose_handles_clamp_drop_and_fold_at_both_midi_boundaries() {
    let up = |policy| NoteGridConfig::Transpose {
        semitones: TransposeSemitones::try_from(24).unwrap(),
        out_of_range: policy,
    };
    let down = |policy| NoteGridConfig::Transpose {
        semitones: TransposeSemitones::try_from(-24).unwrap(),
        out_of_range: policy,
    };

    // High boundary: 120 (C9) + 24 = 144 (C11)
    assert_eq!(
        pitches(run_single(120, 0.8, Some(240), vec![up(NoteRangePolicy::Clamp)]).notes()),
        [127]
    );
    assert!(
        run_single(120, 0.8, Some(240), vec![up(NoteRangePolicy::Drop)])
            .notes()
            .is_empty()
    );
    // 144 folded down by octaves -> 120 (same pitch class C, in 116..=127)
    assert_eq!(
        pitches(run_single(120, 0.8, Some(240), vec![up(NoteRangePolicy::Fold)]).notes()),
        [120]
    );
    // 116 (G#8) + 12 = 128 -> folded back to 116 (G#8)
    let up12 = NoteGridConfig::Transpose {
        semitones: TransposeSemitones::try_from(12).unwrap(),
        out_of_range: NoteRangePolicy::Fold,
    };
    assert_eq!(
        pitches(run_single(116, 0.8, Some(240), vec![up12]).notes()),
        [116]
    );

    // Low boundary: 7 (G-1) - 24 = -17 -> Clamp: 0, Drop: empty, Fold: 7 (G-1)
    assert_eq!(
        pitches(run_single(7, 0.8, Some(240), vec![down(NoteRangePolicy::Clamp)]).notes()),
        [0]
    );
    assert!(
        run_single(7, 0.8, Some(240), vec![down(NoteRangePolicy::Drop)])
            .notes()
            .is_empty()
    );
    assert_eq!(
        pitches(run_single(7, 0.8, Some(240), vec![down(NoteRangePolicy::Fold)]).notes()),
        [7]
    );

    // Out-of-domain semitones are refused by serde.
    assert!(
        serde_json::from_value::<NoteGridConfig>(
            json!({"transpose":{"semitones":49,"out_of_range":"clamp"}})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<NoteGridConfig>(
            json!({"transpose":{"semitones":-49,"out_of_range":"clamp"}})
        )
        .is_err()
    );
}

#[test]
fn note_filter_gates_by_key_velocity_and_invert() {
    let filter = |invert| NoteGridConfig::NoteFilter {
        min_key: MidiNote::new(48).unwrap(),
        max_key: MidiNote::new(72).unwrap(),
        min_velocity: UnitValue::try_from(0.3).unwrap(),
        max_velocity: UnitValue::try_from(0.8).unwrap(),
        invert,
    };

    // Inside window
    assert_eq!(
        run_single(60, 0.5, Some(240), vec![filter(false)])
            .notes()
            .len(),
        1
    );
    assert!(
        run_single(60, 0.5, Some(240), vec![filter(true)])
            .notes()
            .is_empty()
    );

    // Outside key window
    assert!(
        run_single(36, 0.5, Some(240), vec![filter(false)])
            .notes()
            .is_empty()
    );
    assert_eq!(
        run_single(36, 0.5, Some(240), vec![filter(true)])
            .notes()
            .len(),
        1
    );

    // Outside velocity window
    assert!(
        run_single(60, 0.95, Some(240), vec![filter(false)])
            .notes()
            .is_empty()
    );
    assert_eq!(
        run_single(60, 0.95, Some(240), vec![filter(true)])
            .notes()
            .len(),
        1
    );
}

#[test]
fn velocity_mapper_scales_curves_inverts_and_fixes_velocity() {
    let vel = |cfg| {
        run_single(60, 0.5, Some(240), vec![cfg]).notes()[0]
            .velocity()
            .as_unit()
            .as_normalized()
            .as_f32()
    };

    let scale_linear = NoteGridConfig::VelocityMapper {
        mode: VelocityMapMode::Scale,
        min: UnitValue::try_from(0.2).unwrap(),
        max: UnitValue::try_from(0.8).unwrap(),
        curve: VelocityCurve::LINEAR,
        fixed: UnitValue::try_from(0.9).unwrap(),
    };
    assert!((vel(scale_linear) - 0.5).abs() < 1e-5);

    let soft_lift = NoteGridConfig::VelocityMapper {
        mode: VelocityMapMode::Scale,
        min: UnitValue::MIN,
        max: UnitValue::MAX,
        curve: VelocityCurve::try_from(0.5).unwrap(),
        fixed: UnitValue::MAX,
    };
    let hard_push = NoteGridConfig::VelocityMapper {
        mode: VelocityMapMode::Scale,
        min: UnitValue::MIN,
        max: UnitValue::MAX,
        curve: VelocityCurve::try_from(-0.5).unwrap(),
        fixed: UnitValue::MAX,
    };
    assert!(vel(soft_lift) > 0.65 && vel(hard_push) < 0.35);

    // Exact endpoint preservation (Codex M4): VelocityMapper(0.35..0.95) -> NoteFilter(max=0.95).
    let chained = run_single(
        60,
        1.0,
        Some(240),
        vec![
            NoteGridConfig::VelocityMapper {
                mode: VelocityMapMode::Scale,
                min: UnitValue::try_from(0.35).unwrap(),
                max: UnitValue::try_from(0.95).unwrap(),
                curve: VelocityCurve::LINEAR,
                fixed: UnitValue::MAX,
            },
            NoteGridConfig::NoteFilter {
                min_key: MidiNote::MIN,
                max_key: MidiNote::MAX,
                min_velocity: UnitValue::try_from(0.35).unwrap(),
                max_velocity: UnitValue::try_from(0.95).unwrap(),
                invert: false,
            },
        ],
    );
    assert_eq!(chained.notes().len(), 1);
    assert_eq!(
        chained.notes()[0]
            .velocity()
            .as_unit()
            .as_normalized()
            .as_f32(),
        0.95_f32
    );

    let invert = NoteGridConfig::VelocityMapper {
        mode: VelocityMapMode::Invert,
        min: UnitValue::try_from(0.0).unwrap(),
        max: UnitValue::try_from(1.0).unwrap(),
        curve: VelocityCurve::LINEAR,
        fixed: UnitValue::try_from(0.5).unwrap(),
    };
    let inv_out = run_single(60, 0.25, Some(240), vec![invert]).notes()[0]
        .velocity()
        .as_unit()
        .as_normalized()
        .as_f32();
    assert!((inv_out - 0.75).abs() < 1e-5);

    let fixed = NoteGridConfig::VelocityMapper {
        mode: VelocityMapMode::Fixed,
        min: UnitValue::MIN,
        max: UnitValue::MAX,
        curve: VelocityCurve::LINEAR,
        fixed: UnitValue::try_from(0.625).unwrap(),
    };
    assert!((vel(fixed) - 0.625).abs() < 1e-5);

    // Out-of-range curve refused.
    assert!(VelocityCurve::try_from(1.5).is_err());
    assert!(VelocityCurve::try_from(f32::NAN).is_err());
}

#[test]
fn note_length_handles_fixed_scale_clamp_and_open_notes() {
    let fixed = NoteGridConfig::NoteLength {
        mode: NoteLengthMode::Fixed,
        fixed: NoteLengthTicks::try_from(360).unwrap(),
        scale: NoteLengthScale::UNITY,
        min: NoteLengthTicks::try_from(60).unwrap(),
        max: NoteLengthTicks::try_from(960).unwrap(),
    };
    let scale = NoteGridConfig::NoteLength {
        mode: NoteLengthMode::Scale,
        fixed: NoteLengthTicks::try_from(360).unwrap(),
        scale: NoteLengthScale::try_from(2.5).unwrap(),
        min: NoteLengthTicks::try_from(60).unwrap(),
        max: NoteLengthTicks::try_from(960).unwrap(),
    };
    let clamp = NoteGridConfig::NoteLength {
        mode: NoteLengthMode::Clamp,
        fixed: NoteLengthTicks::try_from(360).unwrap(),
        scale: NoteLengthScale::UNITY,
        min: NoteLengthTicks::try_from(120).unwrap(),
        max: NoteLengthTicks::try_from(480).unwrap(),
    };

    // Finite duration
    assert_eq!(
        run_single(60, 0.8, Some(240), vec![fixed.clone()]).notes()[0].duration(),
        Some(TickSpan::new(360))
    );
    assert_eq!(
        run_single(60, 0.8, Some(240), vec![scale.clone()]).notes()[0].duration(),
        Some(TickSpan::new(600))
    );
    assert_eq!(
        run_single(60, 0.8, Some(40), vec![clamp.clone()]).notes()[0].duration(),
        Some(TickSpan::new(120))
    );
    assert_eq!(
        run_single(60, 0.8, Some(900), vec![clamp.clone()]).notes()[0].duration(),
        Some(TickSpan::new(480))
    );

    // Open notes (`duration: None`): Fixed sets Some(fixed), Scale & Clamp preserve None.
    assert_eq!(
        run_single(60, 0.8, None, vec![fixed]).notes()[0].duration(),
        Some(TickSpan::new(360))
    );
    assert_eq!(
        run_single(60, 0.8, None, vec![scale]).notes()[0].duration(),
        None
    );
    assert_eq!(
        run_single(60, 0.8, None, vec![clamp]).notes()[0].duration(),
        None
    );

    // Invalid bounds refused.
    assert!(NoteLengthTicks::try_from(0).is_err());
    assert!(NoteLengthScale::try_from(0.0).is_err());
    assert!(NoteLengthScale::try_from(f32::INFINITY).is_err());
}

#[test]
fn chord_diatonic_mode_inversions_and_out_of_range_preserve_identities() {
    let diatonic_triad = |inversion: i8, policy| NoteGridConfig::Chord {
        intervals: [0, 2, 4].into_iter().map(ChromaticInterval::new).collect(),
        selection: ChordSelection::All,
        strum: TickSpan::new(0),
        direction: StrumDirection::Up,
        mode: ChordMode::Diatonic,
        root: PitchClass::try_from(0).unwrap(),
        mask: ScaleMask::try_from(0b1010_1011_0101).unwrap(), // C major
        inversion: ChordInversion::try_from(inversion).unwrap(),
        out_of_range: policy,
    };

    // C4 -> C major [60, 64, 67]; D4 -> D minor [62, 65, 69]; B4 -> B dim [71, 74, 77]
    assert_eq!(
        pitches(
            run_single(
                60,
                0.8,
                Some(240),
                vec![diatonic_triad(0, NoteRangePolicy::Clamp)]
            )
            .notes()
        ),
        [60, 64, 67]
    );
    assert_eq!(
        pitches(
            run_single(
                62,
                0.8,
                Some(240),
                vec![diatonic_triad(0, NoteRangePolicy::Clamp)]
            )
            .notes()
        ),
        [62, 65, 69]
    );
    assert_eq!(
        pitches(
            run_single(
                71,
                0.8,
                Some(240),
                vec![diatonic_triad(0, NoteRangePolicy::Clamp)]
            )
            .notes()
        ),
        [71, 74, 77]
    );

    // Inversions on C major: +1 raises C4 -> C5 ([72, 64, 67]); -1 lowers G4 -> G3 ([60, 64, 55])
    assert_eq!(
        pitches(
            run_single(
                60,
                0.8,
                Some(240),
                vec![diatonic_triad(1, NoteRangePolicy::Clamp)]
            )
            .notes()
        ),
        [72, 64, 67]
    );
    assert_eq!(
        pitches(
            run_single(
                60,
                0.8,
                Some(240),
                vec![diatonic_triad(-1, NoteRangePolicy::Clamp)]
            )
            .notes()
        ),
        [60, 64, 55]
    );

    // Out-of-range Drop preserves original bank EmissionOrdinal on surviving tones.
    let drop_chord = NoteGridConfig::Chord {
        intervals: [0, 12, 24]
            .into_iter()
            .map(ChromaticInterval::new)
            .collect(),
        selection: ChordSelection::All,
        strum: TickSpan::new(0),
        direction: StrumDirection::Up,
        mode: ChordMode::Chromatic,
        root: PitchClass::try_from(0).unwrap(),
        mask: ScaleMask::try_from(2741).unwrap(),
        inversion: ChordInversion::ZERO,
        out_of_range: NoteRangePolicy::Drop,
    };
    let dropped = run_single(115, 0.8, Some(240), vec![drop_chord]);
    assert_eq!(pitches(dropped.notes()), [115, 127]);
    let ordinals: Vec<u32> = dropped
        .notes()
        .iter()
        .map(|n| match n.occurrence().path().last().unwrap() {
            EmissionStep::Node {
                role: EmissionRole::ChordTone(idx),
                ..
            } => idx.get(),
            other => panic!("unexpected step {other:?}"),
        })
        .collect();
    assert_eq!(ordinals, [0, 1]);

    // Dropping the middle tone (ordinal 1) keeps surviving ordinals [0, 2] intact.
    let drop_middle = NoteGridConfig::Chord {
        intervals: [0, 24, 5].into_iter().map(ChromaticInterval::new).collect(),
        selection: ChordSelection::All,
        strum: TickSpan::new(10),
        direction: StrumDirection::Up,
        mode: ChordMode::Chromatic,
        root: PitchClass::try_from(0).unwrap(),
        mask: ScaleMask::try_from(2741).unwrap(),
        inversion: ChordInversion::ZERO,
        out_of_range: NoteRangePolicy::Drop,
    };
    let mid_dropped = run_single(115, 0.8, Some(240), vec![drop_middle]);
    assert_eq!(pitches(mid_dropped.notes()), [115, 120]);
    let mid_ordinals: Vec<u32> = mid_dropped
        .notes()
        .iter()
        .map(|n| match n.occurrence().path().last().unwrap() {
            EmissionStep::Node {
                role: EmissionRole::ChordTone(idx),
                ..
            } => idx.get(),
            other => panic!("unexpected step {other:?}"),
        })
        .collect();
    assert_eq!(mid_ordinals, [0, 2]);
}

#[test]
fn new_note_grid_variants_enforce_strict_decimal_bounds_and_deny_unknown_fields() {
    // Strict decimal refusal before f32 rounding (Codex M3).
    for bad in [
        r#"{"velocity_mapper":{"mode":"scale","min":0.0,"max":1.0,"curve":1.00000001,"fixed":0.8}}"#,
        r#"{"velocity_mapper":{"mode":"scale","min":0.0,"max":1.0,"curve":1e-100,"fixed":0.8}}"#,
        r#"{"note_length":{"mode":"scale","fixed":480,"scale":8.0000001,"min":60,"max":3840}}"#,
        r#"{"note_length":{"mode":"scale","fixed":480,"scale":0.04999999,"min":60,"max":3840}}"#,
        r#"{"transpose":{"semitones":0,"out_of_range":"clamp","extra":1}}"#,
        r#"{"note_filter":{"min_key":0,"max_key":127,"min_velocity":0.0,"max_velocity":1.0,"invert":false,"extra":1}}"#,
    ] {
        assert!(
            serde_json::from_str::<NoteGridConfig>(bad).is_err(),
            "must refuse {bad}"
        );
    }

    // Round-trip every new variant and verify removing each required field fails.
    for valid in [
        json!({"transpose":{"semitones":-12,"out_of_range":"fold"}}),
        json!({"note_filter":{"min_key":36,"max_key":84,"min_velocity":0.1,"max_velocity":0.9,"invert":true}}),
        json!({"velocity_mapper":{"mode":"invert","min":0.2,"max":0.9,"curve":0.25,"fixed":0.75}}),
        json!({"note_length":{"mode":"clamp","fixed":480,"scale":1.5,"min":120,"max":960}}),
    ] {
        let parsed: NoteGridConfig = serde_json::from_value(valid.clone()).unwrap();
        let rt: NoteGridConfig =
            serde_json::from_str(&serde_json::to_string(&parsed).unwrap()).unwrap();
        assert_eq!(rt, parsed);
        let (tag, body) = valid.as_object().unwrap().iter().next().unwrap();
        for field in body.as_object().unwrap().keys() {
            let mut missing = valid.clone();
            missing[tag].as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<NoteGridConfig>(missing).is_err(),
                "{tag} missing {field}"
            );
        }
    }
}
