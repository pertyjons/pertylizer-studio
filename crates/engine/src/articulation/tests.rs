use super::*;
use crate::tuning::TuningTable;

#[test]
fn continuous_glide_hits_exact_endpoints_and_midpoint() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let glide = NoteGlideIntent::new(
        GlideSource::Relative(Semitones::new(12.0).unwrap()),
        Seconds::new(0.1).unwrap(),
        GlideInterpolation::Continuous,
    )
    .unwrap();
    let prepared = PreparedVoiceArticulation::prepare(
        NoteArticulation {
            lane: Default::default(),
            legato: false,
            glide: Some(glide),
            vibrato: None,
        },
        MidiNote::new(60).unwrap(),
        None,
        rate,
    )
    .unwrap();
    assert_eq!(prepared.glide_duration_frames, 4800);

    let mut state = VoiceArticulationState::default();
    state.activate(prepared);

    let s0 = state.next_sample(48_000.0);
    assert!((s0.glide_ratio - 2.0).abs() < 1e-6, "s0={s0:?}");
    assert!((s0.filter_glide_semitones - 12.0).abs() < 1e-6);

    for _ in 1..2400 {
        let _ = state.next_sample(48_000.0);
    }
    let s_mid = state.next_sample(48_000.0);
    assert!(
        (s_mid.glide_ratio - std::f32::consts::SQRT_2).abs() < 1e-5,
        "mid={s_mid:?}"
    );
    assert!((s_mid.filter_glide_semitones - 6.0).abs() < 1e-5);

    for _ in 2401..4800 {
        let _ = state.next_sample(48_000.0);
    }
    let s_end = state.next_sample(48_000.0);
    assert_eq!(s_end.glide_ratio, 1.0);
    assert_eq!(s_end.filter_glide_semitones, 0.0);
}

#[test]
fn stepped_glide_quantizes_chromatically_and_preserves_fractional_endpoints() {
    let rate = SampleRate::new(48_000.0).unwrap();
    for offset in [3.5_f32, -3.5_f32] {
        let glide = NoteGlideIntent::new(
            GlideSource::Relative(Semitones::new(offset).unwrap()),
            Seconds::new(0.01).unwrap(),
            GlideInterpolation::Stepped,
        )
        .unwrap();
        let prepared = PreparedVoiceArticulation::prepare(
            NoteArticulation {
                lane: Default::default(),
                legato: false,
                glide: Some(glide),
                vibrato: None,
            },
            MidiNote::new(60).unwrap(),
            None,
            rate,
        )
        .unwrap();
        let mut state = VoiceArticulationState::default();
        state.activate(prepared);

        // Sample 0 keeps the exact fractional source endpoint.
        let first = state.next_sample(48_000.0);
        assert!((first.filter_glide_semitones - offset).abs() < 1e-6);

        // Intermediate samples land only on whole chromatic semitones.
        for _ in 1..prepared.glide_duration_frames {
            let sample = state.next_sample(48_000.0);
            let frac =
                (sample.filter_glide_semitones - sample.filter_glide_semitones.round()).abs();
            assert!(
                frac < 1e-6,
                "intermediate stepped sample must be whole semitone: {sample:?}"
            );
        }

        // Completion lands on exact target (0 st).
        let end = state.next_sample(48_000.0);
        assert_eq!(end.glide_ratio, 1.0);
        assert_eq!(end.filter_glide_semitones, 0.0);
    }
}

#[test]
fn explicit_zero_time_glide_overrides_instrument_glide_without_sliding() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let glide = NoteGlideIntent::new(
        GlideSource::Relative(Semitones::new(12.0).unwrap()),
        Seconds::ZERO,
        GlideInterpolation::Continuous,
    )
    .unwrap();
    let prepared = PreparedVoiceArticulation::prepare(
        NoteArticulation {
            lane: Default::default(),
            legato: false,
            glide: Some(glide),
            vibrato: None,
        },
        MidiNote::new(60).unwrap(),
        None,
        rate,
    )
    .unwrap();
    assert!(prepared.override_glide);
    assert_eq!(prepared.glide_duration_frames, 0);

    let mut state = VoiceArticulationState::default();
    state.activate(prepared);
    assert!(state.is_active());
    let sample = state.next_sample(48_000.0);
    assert_eq!(sample.glide_ratio, 1.0);
    assert_eq!(sample.filter_glide_semitones, 0.0);
}

#[test]
fn key_glide_uses_scope_tuning_ratio_in_19_tet() {
    let table = PreparedTuning::prepare(&TuningTable::equal_temperament_19()).unwrap();
    let rate = SampleRate::new(48_000.0).unwrap();
    let target = MidiNote::new(60).unwrap();
    let source = MidiNote::new(72).unwrap(); // 12 steps in 19-TET != 12 chromatic semitones
    let glide = NoteGlideIntent::new(
        GlideSource::Key(source),
        Seconds::new(0.1).unwrap(),
        GlideInterpolation::Continuous,
    )
    .unwrap();
    let prepared = PreparedVoiceArticulation::prepare(
        NoteArticulation {
            lane: Default::default(),
            legato: false,
            glide: Some(glide),
            vibrato: None,
        },
        target,
        Some(&table),
        rate,
    )
    .unwrap();
    let expected_st = 12.0 * (12.0_f32 / 19.0_f32);
    assert!(
        (prepared.glide_from_semitones - expected_st).abs() < 1e-4,
        "got {} expected {}",
        prepared.glide_from_semitones,
        expected_st
    );
}

#[test]
fn vibrato_fades_in_linearly_and_inverts_for_negative_depth() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let pos_vib = NoteVibratoIntent::new(
        Semitones::new(1.0).unwrap(),
        Hertz::new(10.0).unwrap(),
        Seconds::new(0.05).unwrap(), // 2400 frames
        VibratoShape::Square,
    )
    .unwrap();
    let neg_vib = NoteVibratoIntent::new(
        Semitones::new(-1.0).unwrap(),
        Hertz::new(10.0).unwrap(),
        Seconds::new(0.05).unwrap(),
        VibratoShape::Square,
    )
    .unwrap();
    let mut s_pos = VoiceArticulationState::default();
    let mut s_neg = VoiceArticulationState::default();
    s_pos.activate(
        PreparedVoiceArticulation::prepare(
            NoteArticulation {
                lane: Default::default(),
                legato: false,
                glide: None,
                vibrato: Some(pos_vib),
            },
            MidiNote::new(60).unwrap(),
            None,
            rate,
        )
        .unwrap(),
    );
    s_neg.activate(
        PreparedVoiceArticulation::prepare(
            NoteArticulation {
                lane: Default::default(),
                legato: false,
                glide: None,
                vibrato: Some(neg_vib),
            },
            MidiNote::new(60).unwrap(),
            None,
            rate,
        )
        .unwrap(),
    );

    // At sample 0 with positive fade_in, depth starts at 0.0 -> ratio 1.0.
    let p0 = s_pos.next_sample(48_000.0);
    let n0 = s_neg.next_sample(48_000.0);
    assert_eq!(p0.vibrato_ratio, 1.0);
    assert_eq!(n0.vibrato_ratio, 1.0);
    assert_eq!(p0.glide_ratio, 0.0);

    // At sample 1200 (halfway through 50ms fade, phase = 0.25 -> square = +1.0): +0.5 st vs -0.5 st.
    for _ in 1..1200 {
        let _ = s_pos.next_sample(48_000.0);
        let _ = s_neg.next_sample(48_000.0);
    }
    let p_half = s_pos.next_sample(48_000.0);
    let n_half = s_neg.next_sample(48_000.0);
    assert!((p_half.vibrato_ratio - (0.5_f32 / 12.0).exp2()).abs() < 1e-5);
    assert!((n_half.vibrato_ratio - (-0.5_f32 / 12.0).exp2()).abs() < 1e-5);
}
