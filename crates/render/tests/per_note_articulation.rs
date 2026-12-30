use perty_core::oscillator::Waveform;
use perty_core::{
    midi::MidiNote,
    units::{DeviceSampleRate, Gain, Hertz, Milliseconds, Seconds, Semitones},
};
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::{
        AllocationAuthority,
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
    },
    automation::SongTick,
    graph::NodeDefinition,
    native::AuthoredSeconds,
    notes::{
        ClipTick, GlideFrom, GlideInterpolation, Note, NoteExpression, NoteGlide, NoteVelocity,
        TickSpan, Vibrato, VibratoShape,
    },
    patterns::ClipLength,
    sampling::UnitValue,
    timeline::{LoopMode, PatternPlacement, Placement},
    tuning::{TuningDefinition, TuningPreset, TuningSelection},
    values::{
        GlideTime, LinearGain, ModulationRate, NoteTime, PitchOffset, ProjectSeed, Transpose,
    },
};
use perty_render::owned_patch::jobs::ArrangementPreview;
use std::io::Cursor;

fn decode_subtractive() -> (
    perty_project::document::ProjectCandidate,
    perty_project::assets::CanonicalAssets,
) {
    let source = include_bytes!("../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    (document.into_candidate(), assets)
}

fn rms(frames: &[[f32; 2]]) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let sum: f64 = frames
        .iter()
        .map(|f| f64::from(f[0]) * f64::from(f[0]) + f64::from(f[1]) * f64::from(f[1]))
        .sum();
    (sum / (frames.len() as f64 * 2.0)).sqrt() as f32
}

/// Estimates fundamental frequency of a mono sine-like signal window via
/// positive-going zero-crossing intervals (with linear interpolation).
fn estimate_hz(frames: &[[f32; 2]], sample_rate: f32) -> f32 {
    let mut crossings = Vec::new();
    for i in 1..frames.len() {
        let prev = frames[i - 1][0];
        let curr = frames[i][0];
        if prev <= 0.0 && curr > 0.0 {
            let frac = -prev / (curr - prev);
            crossings.push((i - 1) as f32 + frac);
        }
    }
    assert!(
        crossings.len() >= 3,
        "expected >= 3 positive zero crossings, got {}",
        crossings.len()
    );
    let span = crossings[crossings.len() - 1] - crossings[0];
    let periods = (crossings.len() - 1) as f32;
    sample_rate * periods / span
}

struct TestVoiceConfig {
    attack_s: f32,
    decay_s: f32,
    sustain: f32,
    placed_transpose_st: f32,
    instrument_transpose_st: f32,
    tuning_preset: Option<TuningPreset>,
    pattern_ticks: u64,
}

impl Default for TestVoiceConfig {
    fn default() -> Self {
        Self {
            attack_s: 0.001,
            decay_s: 0.001,
            sustain: 1.0,
            placed_transpose_st: 0.0,
            instrument_transpose_st: 0.0,
            tuning_preset: None,
            pattern_ticks: 3840,
        }
    }
}

fn build_snapshot(
    config: &TestVoiceConfig,
    make_notes: impl FnOnce(&mut dyn FnMut() -> perty_project::identity::NoteId) -> Vec<Note>,
) -> ProjectSnapshot {
    let (mut candidate, assets) = decode_subtractive();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();

    if let Some(preset) = config.tuning_preset {
        let tuning_id = batch.allocate().unwrap();
        let mapping_id = batch.allocate().unwrap();
        let tuning = TuningDefinition::from_builtin(preset, tuning_id, mapping_id).unwrap();
        candidate.tunings.push(tuning);
        candidate.instruments[0].performance.tuning =
            TuningSelection::Definition { tuning: tuning_id };
    }

    candidate.instruments[0].performance.transpose =
        Transpose::try_from(Semitones::new(config.instrument_transpose_st).unwrap()).unwrap();
    candidate.instruments[0].performance.glide_override = None;
    candidate.instruments[0]
        .performance
        .velocity_amp_sensitivity = UnitValue::MIN;
    candidate.instruments[0]
        .performance
        .velocity_filter_sensitivity = UnitValue::MIN;

    for node in &mut candidate.instruments[0].patch.graph.nodes {
        match &mut node.definition {
            NodeDefinition::Oscillator(osc) => {
                osc.waveform = Waveform::Sine;
                osc.detune =
                    perty_project::values::AuthoredCents::try_from(perty_core::units::Cents::ZERO)
                        .unwrap();
                osc.octave = Transpose::try_from(Semitones::ZERO).unwrap();
                osc.glide_time = GlideTime::try_from(Seconds::ZERO).unwrap();
                osc.unison_voices = perty_project::values::UnisonVoiceCount::try_from(1).unwrap();
                osc.level = LinearGain::try_from(Gain::UNITY).unwrap();
            }
            NodeDefinition::Envelope(env) => {
                env.attack =
                    AuthoredSeconds::try_from(Seconds::new(config.attack_s).unwrap()).unwrap();
                env.decay =
                    AuthoredSeconds::try_from(Seconds::new(config.decay_s).unwrap()).unwrap();
                env.sustain = UnitValue::try_from(config.sustain).unwrap();
                env.release = AuthoredSeconds::try_from(Seconds::new(0.01).unwrap()).unwrap();
                env.velocity_sensitivity = UnitValue::MIN;
            }
            NodeDefinition::Filter(filter) => {
                filter.cutoff =
                    perty_project::values::Frequency::try_from(Hertz::new(20_000.0).unwrap())
                        .unwrap();
                filter.resonance = UnitValue::MIN;
                filter.key_tracking = UnitValue::MIN;
                filter.drive = LinearGain::try_from(Gain::UNITY).unwrap();
            }
            _ => {}
        }
    }

    candidate.instruments[0].channel.inserts.nodes.clear();
    candidate.instruments[0].channel.inserts.edges.clear();
    candidate.instruments[0].channel.insert_order.clear();
    candidate.master.effects.nodes.clear();
    candidate.master.effects.edges.clear();
    candidate.master.effect_order.clear();
    candidate.editor.layouts.clear();
    candidate.editor.note_lanes.clear();

    let mut alloc_note = || batch.allocate().unwrap();
    let notes = make_notes(&mut alloc_note);
    let note_order: Vec<_> = notes.iter().map(|n| n.id).collect();
    let pattern = &mut candidate.patterns[0];
    pattern.length = ClipLength::try_from(config.pattern_ticks).unwrap();
    pattern.notes = notes;
    pattern.note_order = note_order;
    let pattern_id = pattern.id;

    let track_id = candidate.tracks[0].id();
    let placement_id = batch.allocate().unwrap();
    candidate.placements = vec![Placement::Pattern(PatternPlacement {
        id: placement_id,
        track: track_id,
        pattern: pattern_id,
        start: SongTick::new(0),
        length_override: None,
        loop_mode: LoopMode::Clip,
        transpose: Transpose::try_from(Semitones::new(config.placed_transpose_st).unwrap())
            .unwrap(),
        gain: LinearGain::try_from(Gain::UNITY).unwrap(),
        node_bindings: Vec::new(),
    })];
    candidate.transport.default_tempo =
        perty_project::transport::TempoBpm::try_from(120.0).unwrap();
    candidate.transport.tempo_changes.clear();
    candidate.seed = Some(ProjectSeed::new(42));
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    registry.open(candidate, assets).unwrap().snapshot()
}

fn plain_note(
    id: perty_project::identity::NoteId,
    start: u64,
    duration: u64,
    pitch: MidiNote,
) -> Note {
    Note {
        id,
        start: ClipTick::new(start),
        duration: Some(TickSpan::new(duration)),
        pitch,
        velocity: NoteVelocity::new(UnitValue::try_from(0.8).unwrap()),
        legato: false,
        glide: None,
        expression: None,
        ornament: None,
        note_graph: None,
    }
}

#[test]
fn per_note_legato_continues_envelope_ignores_gate_and_respects_gap() {
    // Fast attack + pluck decay to low sustain (0.2): an ordinary retrigger spikes
    // back to 1.0 at frame 24_000, while legato stays smoothly at sustain 0.2.
    let config = TestVoiceConfig {
        attack_s: 0.005,
        decay_s: 0.08,
        sustain: 0.2,
        pattern_ticks: 2880,
        ..Default::default()
    };

    // 1. Plain abutting notes: second note retriggers attack spike at t = 0.5 s.
    let plain_snap = build_snapshot(&config, |alloc| {
        vec![
            plain_note(alloc(), 0, 960, MidiNote::C4),
            plain_note(alloc(), 960, 960, MidiNote::new(64).unwrap()),
        ]
    });
    let plain_audio =
        ArrangementPreview::prepare(&plain_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    // 2. Legato abutting notes with short gate=0.25 on the second note:
    // envelope stays smoothly at sustain without retrigger spike, pitch shifts to E4,
    // and gate is ignored.
    let legato_snap = build_snapshot(&config, |alloc| {
        let mut second = plain_note(alloc(), 960, 960, MidiNote::new(64).unwrap());
        second.legato = true;
        second.expression = Some(NoteExpression {
            vibrato: None,
            accent: None,
            gate: Some(UnitValue::try_from(0.25).unwrap()),
            ghost: false,
            probability: None,
        });
        vec![plain_note(alloc(), 0, 960, MidiNote::C4), second]
    });
    let legato_audio =
        ArrangementPreview::prepare(&legato_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    // 3. 1-tick gap breaks legato -> falls back to ordinary attack spike.
    let gap_snap = build_snapshot(&config, |alloc| {
        let mut second = plain_note(alloc(), 960, 960, MidiNote::new(64).unwrap());
        second.legato = true;
        vec![plain_note(alloc(), 0, 959, MidiNote::C4), second]
    });
    let gap_audio = ArrangementPreview::prepare(&gap_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();

    // At 120 BPM & 48 kHz, tick 960 = 0.5 s = frame 24_000.
    let plain_onset_rms = rms(&plain_audio.stereo()[24_200..26_000]);
    let legato_onset_rms = rms(&legato_audio.stereo()[24_200..26_000]);
    let gap_onset_rms = rms(&gap_audio.stereo()[24_200..26_000]);
    let sustain_ref = rms(&legato_audio.stereo()[18_000..22_000]);

    assert!(
        (legato_onset_rms - sustain_ref).abs() < sustain_ref * 0.15,
        "legato onset must stay at sustain without attack retrigger (onset={legato_onset_rms}, ref={sustain_ref})"
    );
    assert!(
        plain_onset_rms > legato_onset_rms * 2.5,
        "plain attack must retrigger spike vs legato (plain={plain_onset_rms}, legato={legato_onset_rms})"
    );
    assert!(
        gap_onset_rms > legato_onset_rms * 2.5,
        "1-tick gap must break legato and retrigger attack (gap={gap_onset_rms}, legato={legato_onset_rms})"
    );

    // Pitch on legato note should be E4 (~329.63 Hz) and remain sounding past 0.25 gate (frame 30_000).
    let legato_late_window = &legato_audio.stereo()[36_000..44_000];
    assert!(
        rms(legato_late_window) > sustain_ref * 0.85,
        "legato note must ignore expression.gate and sustain to its full duration"
    );
    let e4_hz = estimate_hz(legato_late_window, 48_000.0);
    assert!(
        (e4_hz - 329.63).abs() < 3.0,
        "expected E4 (~329.63 Hz) on legato repitch, got {e4_hz:.2} Hz"
    );
}

#[test]
fn per_note_legato_skips_probability_zero_predecessor() {
    let config = TestVoiceConfig {
        attack_s: 0.20,
        pattern_ticks: 2880,
        ..Default::default()
    };

    let snap = build_snapshot(&config, |alloc| {
        let mut first = plain_note(alloc(), 0, 960, MidiNote::C4);
        first.expression = Some(NoteExpression {
            vibrato: None,
            accent: None,
            gate: None,
            ghost: false,
            probability: Some(UnitValue::MIN),
        });
        let mut second = plain_note(alloc(), 960, 960, MidiNote::new(64).unwrap());
        second.legato = true;
        vec![first, second]
    });

    let audio = ArrangementPreview::prepare(&snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();

    assert!(
        rms(&audio.stereo()[0..23_500]) < 1e-6,
        "probability-zero predecessor must be silent"
    );
    assert!(
        rms(&audio.stereo()[36_000..44_000]) > 0.05,
        "legato note after probability-zero predecessor must fall back to ordinary attack and sound"
    );
    let hz = estimate_hz(&audio.stereo()[36_000..44_000], 48_000.0);
    assert!(
        (hz - 329.63).abs() < 3.0,
        "expected E4 (~329.63 Hz), got {hz:.2} Hz"
    );
}

#[test]
fn per_note_glide_continuous_stepped_and_19tet_transposed_pitch() {
    // 1. Continuous vs Stepped relative glide (-12 st over 200 ms on C5).
    let base_cfg = TestVoiceConfig {
        attack_s: 0.001,
        pattern_ticks: 1920,
        ..Default::default()
    };
    let make_glide_snap = |interpolation: GlideInterpolation| {
        build_snapshot(&base_cfg, |alloc| {
            let mut n = plain_note(alloc(), 0, 1440, MidiNote::new(72).unwrap());
            n.glide = Some(NoteGlide {
                from: GlideFrom::Semitones(
                    PitchOffset::try_from(Semitones::new(-12.0).unwrap()).unwrap(),
                ),
                time: NoteTime::try_from(Milliseconds::new(200.0).unwrap()).unwrap(),
                interpolation,
            });
            vec![n]
        })
    };

    let cont = ArrangementPreview::prepare(
        &make_glide_snap(GlideInterpolation::Continuous),
        DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .unwrap()
    .unwrap();
    let step = ArrangementPreview::prepare(
        &make_glide_snap(GlideInterpolation::Stepped),
        DeviceSampleRate::DVD_QUALITY,
        || false,
    )
    .unwrap()
    .unwrap();

    // Early pitch near C4 (~261.6 Hz), settled pitch at C5 (~523.3 Hz).
    let early_hz = estimate_hz(&cont.stereo()[100..1500], 48_000.0);
    let settled_hz = estimate_hz(&cont.stereo()[14_000..22_000], 48_000.0);
    assert!(
        (260.0..300.0).contains(&early_hz),
        "expected glide to start near C4, got {early_hz:.2} Hz"
    );
    assert!(
        (settled_hz - 523.25).abs() < 3.0,
        "expected settled pitch at C5 (~523.25 Hz), got {settled_hz:.2} Hz"
    );

    let max_mid_diff = cont.stereo()[2_000..9_000]
        .iter()
        .zip(&step.stereo()[2_000..9_000])
        .map(|(a, b)| (a[0] - b[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_mid_diff > 0.04,
        "Continuous and Stepped glide must differ audibly mid-glide (diff={max_mid_diff})"
    );

    // 2. GlideFrom::Pitch under 19-TET with placement transpose (+2) and instrument transpose (+3).
    // Source key = 60 + 2 + 3 = 65 -> 4 steps below A4(69) in 19-TET => 440 * 2^(-4/19) = 380.26 Hz.
    // Target key = 72 + 2 + 3 = 77 -> 8 steps above A4(69) in 19-TET => 440 * 2^(+8/19) = 589.18 Hz.
    let et19_cfg = TestVoiceConfig {
        attack_s: 0.001,
        placed_transpose_st: 2.0,
        instrument_transpose_st: 3.0,
        tuning_preset: Some(TuningPreset::ET19),
        pattern_ticks: 1920,
        ..Default::default()
    };
    let et19_snap = build_snapshot(&et19_cfg, |alloc| {
        let mut n = plain_note(alloc(), 0, 1440, MidiNote::new(72).unwrap());
        n.glide = Some(NoteGlide {
            from: GlideFrom::Pitch(MidiNote::C4),
            time: NoteTime::try_from(Milliseconds::new(400.0).unwrap()).unwrap(),
            interpolation: GlideInterpolation::Continuous,
        });
        vec![n]
    });
    let et19_audio =
        ArrangementPreview::prepare(&et19_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();

    let et19_early = estimate_hz(&et19_audio.stereo()[100..1500], 48_000.0);
    let et19_settled = estimate_hz(&et19_audio.stereo()[22_000..30_000], 48_000.0);
    assert!(
        (376.0..400.0).contains(&et19_early),
        "19-TET transposed GlideFrom::Pitch must start near 380.26 Hz (not 12-TET 349.23 Hz), got {et19_early:.2} Hz"
    );
    assert!(
        (et19_settled - 589.18).abs() < 4.0,
        "19-TET transposed target must settle at ~589.18 Hz, got {et19_settled:.2} Hz"
    );
}

#[test]
fn per_note_vibrato_fade_in_and_depth() {
    let config = TestVoiceConfig {
        attack_s: 0.001,
        pattern_ticks: 2880,
        ..Default::default()
    };

    let vib_snap = build_snapshot(&config, |alloc| {
        let mut n = plain_note(alloc(), 0, 1920, MidiNote::A4);
        n.expression = Some(NoteExpression {
            vibrato: Some(Vibrato {
                depth: PitchOffset::try_from(Semitones::new(2.0).unwrap()).unwrap(),
                rate: ModulationRate::try_from(Hertz::new(6.0).unwrap()).unwrap(),
                delay: NoteTime::try_from(Milliseconds::new(200.0).unwrap()).unwrap(),
                shape: VibratoShape::Sine,
            }),
            accent: None,
            gate: None,
            ghost: false,
            probability: None,
        });
        vec![n]
    });

    let audio = ArrangementPreview::prepare(&vib_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();

    // Early window (10..35 ms): fade-in starts from 0 so pitch stays close to 440 Hz.
    let early_hz = estimate_hz(&audio.stereo()[480..1_680], 48_000.0);
    assert!(
        (early_hz - 440.0).abs() < 12.0,
        "vibrato fade-in must start near 440 Hz, got {early_hz:.2} Hz"
    );

    // After 200 ms fade-in (220..600 ms): scan 25 ms windows to observe full +/- 2 st swing
    // (392.0 Hz .. 493.9 Hz).
    let mut min_hz = f32::INFINITY;
    let mut max_hz = 0.0_f32;
    for start in (10_560..28_800).step_by(480) {
        let hz = estimate_hz(&audio.stereo()[start..start + 1_200], 48_000.0);
        min_hz = min_hz.min(hz);
        max_hz = max_hz.max(hz);
    }
    assert!(
        max_hz > 480.0 && min_hz < 405.0,
        "expected +/-2 st vibrato excursion (min < 405, max > 480), got min={min_hz:.2} Hz, max={max_hz:.2} Hz"
    );
}

#[test]
fn per_note_articulation_refuses_out_of_range_and_out_of_midi_transposed_glide_source() {
    // 1. Placement transpose pushes GlideFrom::Pitch(120) out of MIDI range.
    let placed_oob = build_snapshot(
        &TestVoiceConfig {
            placed_transpose_st: 12.0,
            ..Default::default()
        },
        |alloc| {
            let mut n = plain_note(alloc(), 0, 480, MidiNote::new(60).unwrap());
            n.glide = Some(NoteGlide {
                from: GlideFrom::Pitch(MidiNote::new(120).unwrap()),
                time: NoteTime::try_from(Milliseconds::new(50.0).unwrap()).unwrap(),
                interpolation: GlideInterpolation::Continuous,
            });
            vec![n]
        },
    );
    let err = ArrangementPreview::prepare(&placed_oob, DeviceSampleRate::DVD_QUALITY, || false)
        .err()
        .expect("out-of-MIDI placement-transposed glide source must refuse");
    assert!(
        err.to_string().contains("glide source pitch"),
        "unexpected error: {err}"
    );

    // 2. Instrument transpose pushes GlideFrom::Pitch(120) out of MIDI range.
    let inst_oob = build_snapshot(
        &TestVoiceConfig {
            instrument_transpose_st: 12.0,
            ..Default::default()
        },
        |alloc| {
            let mut n = plain_note(alloc(), 0, 480, MidiNote::new(60).unwrap());
            n.glide = Some(NoteGlide {
                from: GlideFrom::Pitch(MidiNote::new(120).unwrap()),
                time: NoteTime::try_from(Milliseconds::new(50.0).unwrap()).unwrap(),
                interpolation: GlideInterpolation::Continuous,
            });
            vec![n]
        },
    );
    let err = ArrangementPreview::prepare(&inst_oob, DeviceSampleRate::DVD_QUALITY, || false)
        .err()
        .expect("out-of-MIDI instrument-transposed glide source must refuse");
    assert!(
        err.to_string().contains("glide source pitch"),
        "unexpected error: {err}"
    );

    // 3. Glide offset > 96 st refuses.
    let huge_glide = build_snapshot(&TestVoiceConfig::default(), |alloc| {
        let mut n = plain_note(alloc(), 0, 480, MidiNote::C4);
        n.glide = Some(NoteGlide {
            from: GlideFrom::Semitones(
                PitchOffset::try_from(Semitones::new(100.0).unwrap()).unwrap(),
            ),
            time: NoteTime::try_from(Milliseconds::new(50.0).unwrap()).unwrap(),
            interpolation: GlideInterpolation::Continuous,
        });
        vec![n]
    });
    assert!(
        ArrangementPreview::prepare(&huge_glide, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "glide offset > 96 st must refuse"
    );

    // 4. Vibrato rate > 100 Hz refuses.
    let fast_vib = build_snapshot(&TestVoiceConfig::default(), |alloc| {
        let mut n = plain_note(alloc(), 0, 480, MidiNote::C4);
        n.expression = Some(NoteExpression {
            vibrato: Some(Vibrato {
                depth: PitchOffset::try_from(Semitones::new(1.0).unwrap()).unwrap(),
                rate: ModulationRate::try_from(Hertz::new(150.0).unwrap()).unwrap(),
                delay: NoteTime::try_from(Milliseconds::ZERO).unwrap(),
                shape: VibratoShape::Sine,
            }),
            accent: None,
            gate: None,
            ghost: false,
            probability: None,
        });
        vec![n]
    });
    assert!(
        ArrangementPreview::prepare(&fast_vib, DeviceSampleRate::DVD_QUALITY, || false).is_err(),
        "vibrato rate > 100 Hz must refuse"
    );
}
