use crate::compile::{RenderConfig, compile};
use crate::controller::BipolarValue;
use crate::diagnostics::{CompileError, PreparationFault};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoWaveform, ModulationDepth, ModulationUnit,
    NodeId, NoteProducerDeclaration, PlanDeclarations, PortId, SignalDomain, parameters,
};
use crate::node::kernels::{
    self, ControlIndex, InputBuffer, KEYBOARD_KEY, MAX_INPUTS, NodeIo, NodeState, PreparedNode,
    TimedControl,
};
use crate::offline::{OfflineEvent, render_offline};
use crate::profile::HostProfile;
use crate::quantities::{
    Amplitude, ChannelLayout, EventCount, Gain, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
    ParameterValue, PhaseOffset, SampleRate, Seconds, Velocity,
};
use crate::render::{AudioBlockMut, Renderer, TimedEvents};
use crate::schedule::CompiledPayload;
use crate::stream::StreamControl;
use crate::time::{
    FrameCount, PlanPosition, QuantumOffset, QuantumTimeline, SampleTime, StreamAnchor,
};
use crate::voice::filter::MultimodeFilterFrameInputs;
use crate::voice::{
    FilterMode, FilterModel, MultimodeFilterSettings, MultimodeFilterState, PreparedMultimodeFilter,
};

fn default_settings() -> MultimodeFilterSettings {
    MultimodeFilterSettings {
        mode: FilterMode::Lowpass,
        model: FilterModel::Standard,
        cutoff: Hertz::new(1_000.0).unwrap(),
        resonance: NormalizedValue::new(0.0).unwrap(),
        velocity_sensitivity: crate::quantities::NormalizedValue::ZERO,
        key_tracking: NormalizedValue::ZERO,
        drive: Gain::UNITY,
        envelope_amount: BipolarValue::ZERO,
        cutoff_mod: BipolarValue::ZERO,
        morph: NormalizedValue::ZERO,
    }
}

#[test]
fn filter_overload_preserves_the_held_notes_velocity() {
    let settings = MultimodeFilterSettings {
        resonance: NormalizedValue::FULL,
        velocity_sensitivity: NormalizedValue::FULL,
        ..default_settings()
    };
    let prepared =
        PreparedMultimodeFilter::new(settings, SampleRate::new(44_100.0).unwrap()).unwrap();
    let mut state = MultimodeFilterState::initial();
    state.set_velocity(settings.velocity_sensitivity, Velocity::new(0.5).unwrap());
    let mut fresh = state;
    let input = |sample| MultimodeFilterFrameInputs {
        input: sample,
        cutoff_hz: 20_000.0,
        resonance: 1.0,
        ..MultimodeFilterFrameInputs::default()
    };
    let mut recovered = false;
    for _ in 0..64 {
        if state.frame(&prepared, input(f32::MAX)) == 0.0 {
            recovered = true;
            break;
        }
    }
    assert!(
        recovered,
        "the overload fixture must exercise the recovery path"
    );
    assert_eq!(
        state.frame(&prepared, input(0.5)),
        fresh.frame(&prepared, input(0.5))
    );
}

/// Measure steady-state RMS gain of `settings` on a sine at `freq_hz`.
fn sine_gain(settings: MultimodeFilterSettings, freq_hz: f32, amp: f32) -> f32 {
    let rate = SampleRate::new(44_100.0).unwrap();
    let prepared = PreparedMultimodeFilter::new(settings, rate).unwrap();
    let mut state = MultimodeFilterState::initial();
    let total = 4_096_usize;
    let skip = 2_048_usize;
    let mut out_sq = 0.0_f64;
    let mut in_sq = 0.0_f64;
    for n in 0..total {
        let x = amp * (std::f32::consts::TAU * freq_hz * n as f32 / 44_100.0).sin();
        let y = state.frame(
            &prepared,
            MultimodeFilterFrameInputs {
                input: x,
                cutoff_hz: settings.cutoff.as_f32(),
                resonance: settings.resonance.as_f32(),
                ..MultimodeFilterFrameInputs::default()
            },
        );
        assert!(y.is_finite(), "non-finite sample at n={n}");
        if n >= skip {
            out_sq += f64::from(y) * f64::from(y);
            in_sq += f64::from(x) * f64::from(x);
        }
    }
    (out_sq / in_sq.max(1e-30)).sqrt() as f32
}

#[test]
fn all_seven_modes_match_frequency_response_laws_in_standard_and_acid() {
    for model in [FilterModel::Standard, FilterModel::Acid] {
        let base = MultimodeFilterSettings {
            model,
            ..default_settings()
        };

        // Lowpass: passes 150 Hz, strongly attenuates 8000 Hz.
        let lp_lo = sine_gain(base, 150.0, 0.25);
        let lp_hi = sine_gain(base, 8_000.0, 0.25);
        assert!(lp_lo > 0.85, "{model:?} LP low gain = {lp_lo}");
        assert!(lp_hi < 0.08, "{model:?} LP high gain = {lp_hi}");

        // Highpass: attenuates 150 Hz, passes 8000 Hz.
        let hp = MultimodeFilterSettings {
            mode: FilterMode::Highpass,
            ..base
        };
        let hp_lo = sine_gain(hp, 150.0, 0.25);
        let hp_hi = sine_gain(hp, 8_000.0, 0.25);
        assert!(hp_lo < 0.08, "{model:?} HP low gain = {hp_lo}");
        assert!(hp_hi > 0.85, "{model:?} HP high gain = {hp_hi}");

        // Bandpass: peaks at cutoff (1000 Hz), attenuates both sides.
        let bp = MultimodeFilterSettings {
            mode: FilterMode::Bandpass,
            resonance: NormalizedValue::new(0.5).unwrap(),
            ..base
        };
        let bp_lo = sine_gain(bp, 150.0, 0.25);
        let bp_mid = sine_gain(bp, 1_000.0, 0.25);
        let bp_hi = sine_gain(bp, 8_000.0, 0.25);
        assert!(
            bp_mid > bp_lo * 2.5 && bp_mid > bp_hi * 2.5,
            "{model:?} BP: lo={bp_lo}, mid={bp_mid}, hi={bp_hi}"
        );

        // Notch: passes 150 Hz and 8000 Hz, deeply nulls 1000 Hz.
        let notch = MultimodeFilterSettings {
            mode: FilterMode::Notch,
            ..base
        };
        let n_lo = sine_gain(notch, 150.0, 0.25);
        let n_mid = sine_gain(notch, 1_000.0, 0.25);
        let n_hi = sine_gain(notch, 8_000.0, 0.25);
        assert!(
            n_lo > 0.85 && n_hi > 0.85,
            "{model:?} Notch pass: {n_lo}, {n_hi}"
        );
        assert!(n_mid < 0.08, "{model:?} Notch null = {n_mid}");

        // Peak: resonant peak at cutoff above low/high gain when resonance > 0.5.
        let peak = MultimodeFilterSettings {
            mode: FilterMode::Peak,
            resonance: NormalizedValue::new(0.75).unwrap(),
            ..base
        };
        let pk_lo = sine_gain(peak, 150.0, 0.15);
        let pk_mid = sine_gain(peak, 1_000.0, 0.15);
        let pk_hi = sine_gain(peak, 8_000.0, 0.15);
        assert!(
            pk_mid > pk_lo * 1.4 && pk_mid > pk_hi * 1.4,
            "{model:?} Peak: lo={pk_lo}, mid={pk_mid}, hi={pk_hi}"
        );

        // LowShelf: unity low gain (~1.0), ~-6 dB high shelf (~0.5).
        let ls = MultimodeFilterSettings {
            mode: FilterMode::LowShelf,
            ..base
        };
        let ls_lo = sine_gain(ls, 150.0, 0.25);
        let ls_hi = sine_gain(ls, 8_000.0, 0.25);
        assert!(
            (ls_lo - 1.0).abs() < 0.08,
            "{model:?} LowShelf low = {ls_lo}"
        );
        assert!(
            (ls_hi - 0.5).abs() < 0.08,
            "{model:?} LowShelf high = {ls_hi}"
        );

        // HighShelf: ~-6 dB low shelf (~0.5), unity high gain (~1.0).
        let hs = MultimodeFilterSettings {
            mode: FilterMode::HighShelf,
            ..base
        };
        let hs_lo = sine_gain(hs, 150.0, 0.25);
        let hs_hi = sine_gain(hs, 8_000.0, 0.25);
        assert!(
            (hs_lo - 0.5).abs() < 0.08,
            "{model:?} HighShelf low = {hs_lo}"
        );
        assert!(
            (hs_hi - 1.0).abs() < 0.08,
            "{model:?} HighShelf high = {hs_hi}"
        );
    }
}

#[test]
fn all_five_models_are_distinct_fluid_morphs_and_karlsen_screamer_corners_track_hz() {
    let rate = SampleRate::new(44_100.0).unwrap();
    let mut outputs = Vec::new();
    for model in FilterModel::ALL {
        let mut s = default_settings();
        s.model = model;
        s.resonance = NormalizedValue::new(0.6).unwrap();
        s.drive = Gain::new(1.5).unwrap();
        let p = PreparedMultimodeFilter::new(s, rate).unwrap();
        let mut st = MultimodeFilterState::initial();
        let mut buf = Vec::with_capacity(256);
        for n in 0..256 {
            let phase = (n as f32 * 220.0 / 44_100.0).fract();
            let x = 0.6 * (2.0 * phase - 1.0);
            let y = st.frame(
                &p,
                MultimodeFilterFrameInputs {
                    input: x,
                    cutoff_hz: s.cutoff.as_f32(),
                    resonance: s.resonance.as_f32(),
                    ..MultimodeFilterFrameInputs::default()
                },
            );
            assert!(y.is_finite());
            buf.push(y);
        }
        outputs.push((model, buf));
    }

    for i in 0..outputs.len() {
        for j in (i + 1)..outputs.len() {
            let max_diff = outputs[i]
                .1
                .iter()
                .zip(&outputs[j].1)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_diff > 1e-3,
                "models {:?} and {:?} must produce distinct audio (max_diff={max_diff})",
                outputs[i].0,
                outputs[j].0
            );
        }
    }

    // Fluid morph: 0.0 = LP, 1/3 = BP, 2/3 = HP, 1.0 = Notch.
    let fluid_at = |morph: f32| MultimodeFilterSettings {
        model: FilterModel::Fluid,
        morph: NormalizedValue::new(morph).unwrap(),
        ..default_settings()
    };
    assert!(sine_gain(fluid_at(0.0), 150.0, 0.25) > 0.85);
    assert!(sine_gain(fluid_at(0.0), 8_000.0, 0.25) < 0.06);

    assert!(
        sine_gain(fluid_at(1.0 / 3.0), 1_000.0, 0.25)
            > sine_gain(fluid_at(1.0 / 3.0), 150.0, 0.25) * 2.0
    );
    assert!(
        sine_gain(fluid_at(1.0 / 3.0), 1_000.0, 0.25)
            > sine_gain(fluid_at(1.0 / 3.0), 8_000.0, 0.25) * 2.0
    );

    assert!(sine_gain(fluid_at(2.0 / 3.0), 150.0, 0.25) < 0.06);
    assert!(sine_gain(fluid_at(2.0 / 3.0), 8_000.0, 0.25) > 0.85);

    assert!(sine_gain(fluid_at(1.0), 150.0, 0.25) > 0.85);
    assert!(sine_gain(fluid_at(1.0), 1_000.0, 0.25) < 0.05);
    assert!(sine_gain(fluid_at(1.0), 8_000.0, 0.25) > 0.85);

    // Karlsen and Screamer 4-pole lowpass corner tuning at 1000 Hz:
    // At a 1000 Hz 4-pole cascade corner, each pole is -3 dB => ~0.25 (-12 dB) at 1000 Hz
    // (a pi-mistuned Karlsen would be ~0.008 at 1000 Hz!).
    for model in [FilterModel::Karlsen, FilterModel::Screamer] {
        let s = MultimodeFilterSettings {
            model,
            cutoff: Hertz::new(1_000.0).unwrap(),
            resonance: NormalizedValue::ZERO,
            ..default_settings()
        };
        let g_lo = sine_gain(s, 150.0, 0.25);
        let g_corner = sine_gain(s, 1_000.0, 0.25);
        let g_hi = sine_gain(s, 4_000.0, 0.25);
        assert!(g_lo > 0.85, "{model:?} low gain = {g_lo}");
        assert!(
            (0.18..=0.35).contains(&g_corner),
            "{model:?} 4-pole gain at 1000 Hz corner must be near 0.25 (-12 dB), got {g_corner}"
        );
        assert!(g_hi < 0.03, "{model:?} high gain = {g_hi}");
    }
}

#[test]
fn resonance_above_point_ninety_nine_is_accepted_stable_and_sharper_than_point_ninety_nine() {
    let mut s_99 = default_settings();
    s_99.resonance = NormalizedValue::new(0.99).unwrap();
    let mut s_100 = default_settings();
    s_100.resonance = NormalizedValue::new(1.0).unwrap();

    let peak_99 = sine_gain(s_99, 1_000.0, 0.01);
    let peak_100 = sine_gain(s_100, 1_000.0, 0.01);
    assert!(
        peak_100 > peak_99 * 1.5,
        "resonance 1.0 must exceed 0.99 peak: peak_99={peak_99}, peak_100={peak_100}"
    );

    let rate = SampleRate::new(44_100.0).unwrap();
    for model in FilterModel::ALL {
        let mut s = default_settings();
        s.model = model;
        s.resonance = NormalizedValue::FULL;
        s.drive = Gain::new(2.0).unwrap();
        let p = PreparedMultimodeFilter::new(s, rate).unwrap();
        let mut st = MultimodeFilterState::initial();
        let mut max_abs = 0.0_f32;
        for n in 0..2_048 {
            let x = if n == 0 { 1.0 } else { 0.0 };
            let y = st.frame(
                &p,
                MultimodeFilterFrameInputs {
                    input: x,
                    cutoff_hz: s.cutoff.as_f32(),
                    resonance: 1.0,
                    ..MultimodeFilterFrameInputs::default()
                },
            );
            assert!(y.is_finite(), "model {model:?} non-finite at n={n}");
            max_abs = max_abs.max(y.abs());
        }
        // Karlsen's soft-saturated feedback keeps output smoothly bounded without hard clamping.
        let bound = if model == FilterModel::Karlsen {
            2.5
        } else {
            1.0e3
        };
        assert!(
            max_abs < bound,
            "model {model:?} peak at res=1.0 exceeded {bound}: max_abs={max_abs}"
        );
        st.flush_subnormals();
    }
}

#[test]
fn drive_is_continuous_at_unity_and_fluid_is_continuous_at_zero() {
    // Standard and Karlsen drive must have no jump discontinuity crossing drive = 1.0.
    for model in [FilterModel::Standard, FilterModel::Karlsen] {
        let mut s_one = default_settings();
        s_one.model = model;
        s_one.cutoff = Hertz::new(10_000.0).unwrap();
        s_one.drive = Gain::UNITY;
        let mut s_just_above = s_one;
        s_just_above.drive = Gain::new(1.001).unwrap();
        let g_one = sine_gain(s_one, 440.0, 0.8);
        let g_above = sine_gain(s_just_above, 440.0, 0.8);
        assert!(
            (g_above - g_one).abs() < 0.005,
            "{model:?} drive jumped across 1.0: g(1.0)={g_one}, g(1.001)={g_above}"
        );
    }

    // Fluid drive must approach 0 continuously at drive = 0.0 (no jump at 1e-6).
    let mut fl_zero = default_settings();
    fl_zero.model = FilterModel::Fluid;
    fl_zero.cutoff = Hertz::new(10_000.0).unwrap();
    fl_zero.drive = Gain::new(0.0).unwrap();
    let mut fl_tiny = fl_zero;
    fl_tiny.drive = Gain::new(1.0e-5).unwrap();
    assert_eq!(sine_gain(fl_zero, 440.0, 0.8), 0.0);
    assert!(
        sine_gain(fl_tiny, 440.0, 0.8) < 1.0e-4,
        "Fluid drive jumped near zero"
    );
}

#[test]
fn key_tracking_drive_cutoff_cv_and_res_cv_affect_response_accurately() {
    let rate = SampleRate::new(44_100.0).unwrap();

    // 1. Key tracking: at MIDI note 84 (+24 st above C4 = 60), key_tracking = 1.0 raises
    // 500 Hz cutoff to 2000 Hz, so a 1500 Hz sine passes much louder.
    let mut kt_off = default_settings();
    kt_off.cutoff = Hertz::new(500.0).unwrap();
    kt_off.key_tracking = NormalizedValue::ZERO;
    let mut kt_on = kt_off;
    kt_on.key_tracking = NormalizedValue::FULL;

    let gain_at_key = |settings: MultimodeFilterSettings, midi_key: u8| {
        let p = PreparedMultimodeFilter::new(settings, rate).unwrap();
        let mut st = MultimodeFilterState::initial();
        st.set_normalized_key(f32::from(midi_key) / 127.0);
        let mut sq = 0.0_f64;
        for n in 0..2_048 {
            let x = 0.5 * (std::f32::consts::TAU * 1_500.0 * n as f32 / 44_100.0).sin();
            let y = st.frame(
                &p,
                MultimodeFilterFrameInputs {
                    input: x,
                    cutoff_hz: settings.cutoff.as_f32(),
                    resonance: settings.resonance.as_f32(),
                    ..MultimodeFilterFrameInputs::default()
                },
            );
            if n >= 1_024 {
                sq += f64::from(y) * f64::from(y);
            }
        }
        (sq / 1_024.0).sqrt() as f32
    };
    let c4_off = gain_at_key(kt_off, 60);
    let c4_on = gain_at_key(kt_on, 60);
    assert!((c4_off - c4_on).abs() < 1e-6, "C4 is reference note");
    let c6_off = gain_at_key(kt_off, 84);
    let c6_on = gain_at_key(kt_on, 84);
    assert!(
        c6_on > c6_off * 4.0,
        "key tracking at C6 must raise cutoff: off={c6_off}, on={c6_on}"
    );

    // 2. Drive: drive = 0.5 attenuates linearly, drive = 3.0 boosts and saturates above unity.
    let mut drv_half = default_settings();
    drv_half.cutoff = Hertz::new(10_000.0).unwrap();
    drv_half.drive = Gain::new(0.5).unwrap();
    let mut drv_unity = drv_half;
    drv_unity.drive = Gain::UNITY;
    let mut drv_hot = drv_half;
    drv_hot.drive = Gain::new(3.0).unwrap();
    let g_half = sine_gain(drv_half, 440.0, 0.8);
    let g_unity = sine_gain(drv_unity, 440.0, 0.8);
    let g_hot = sine_gain(drv_hot, 440.0, 0.8);
    assert!((g_half / g_unity - 0.5).abs() < 0.02);
    assert!(g_hot > g_unity * 1.10);

    // 3. Direct cutoff_cv scaled by cutoff_mod * envelope_amount * 48 st (with polarity flip).
    let mut cv_s = default_settings();
    cv_s.cutoff = Hertz::new(300.0).unwrap();
    cv_s.cutoff_mod = BipolarValue::MAX;
    cv_s.envelope_amount = BipolarValue::new(0.5).unwrap(); // +24 st at cv=+1 => 1200 Hz
    let p_cv = PreparedMultimodeFilter::new(cv_s, rate).unwrap();

    let eval_cv = |cutoff_cv: f32, res_cv: f32| {
        let mut st = MultimodeFilterState::initial();
        let mut sq = 0.0_f64;
        for n in 0..2_048 {
            let x = 0.5 * (std::f32::consts::TAU * 1_000.0 * n as f32 / 44_100.0).sin();
            let y = st.frame(
                &p_cv,
                MultimodeFilterFrameInputs {
                    input: x,
                    cutoff_hz: cv_s.cutoff.as_f32(),
                    resonance: cv_s.resonance.as_f32(),
                    cutoff_cv,
                    res_cv,
                    glide_semitones: 0.0,
                },
            );
            if n >= 1_024 {
                sq += f64::from(y) * f64::from(y);
            }
        }
        (sq / 1_024.0).sqrt() as f32
    };
    let cv_zero = eval_cv(0.0, 0.0);
    let cv_pos = eval_cv(1.0, 0.0);
    let cv_neg = eval_cv(-1.0, 0.0);
    assert!(cv_pos > cv_zero * 3.0, "positive cutoff_cv opens filter");
    assert!(cv_neg < cv_zero * 0.5, "negative cutoff_cv closes filter");

    // 4. Direct res_cv boosts resonant peak near cutoff.
    let res_zero = eval_cv(1.0, 0.0);
    let res_high = eval_cv(1.0, 0.85);
    assert!(res_high > res_zero * 1.4, "res_cv must increase resonance");
}

#[test]
fn compiled_multimode_filter_routes_mod_matrix_independently_and_handles_voice_key_and_reset() {
    let rate = SampleRate::new(44_100.0).unwrap();
    let profile =
        HostProfile::harness(rate, FrameCount::new(512), ChannelLayout::Stereo).expect("profile");

    // 1. Preparation refusals by exact field name.
    let mut bad_cutoff = default_settings();
    bad_cutoff.cutoff = Hertz::new(22_050.0).unwrap();
    let bad_ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::MultimodeFilter {
                settings: bad_cutoff,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(2), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let err = compile(&bad_ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap_err();
    assert!(matches!(
        err,
        CompileError::NodeNotPreparable {
            fault: PreparationFault::InsertRange { field: "cutoff" },
            ..
        }
    ));

    let mut bad_drive = default_settings();
    bad_drive.drive = Gain::new(-0.2).unwrap();
    assert_eq!(PreparedMultimodeFilter::new(bad_drive, rate), Err("drive"));

    // 2. Non-finite inputs never latch NaN into filter state.
    let prepared = PreparedMultimodeFilter::new(default_settings(), rate).unwrap();
    let mut st = MultimodeFilterState::initial();
    let bad = st.frame(
        &prepared,
        MultimodeFilterFrameInputs {
            input: f32::NAN,
            cutoff_hz: f32::INFINITY,
            resonance: f32::NAN,
            cutoff_cv: f32::INFINITY,
            res_cv: f32::NEG_INFINITY,
            glide_semitones: 0.0,
        },
    );
    assert!(bad.is_finite());
    let after = st.frame(
        &prepared,
        MultimodeFilterFrameInputs {
            input: 0.5,
            cutoff_hz: 1_000.0,
            resonance: 0.5,
            ..MultimodeFilterFrameInputs::default()
        },
    );
    assert!(after.is_finite());

    // 3. Independent Mod Matrix routes: FILTER_CUTOFF alone AND FILTER_RESONANCE alone
    // must each alter rendered audio independently.
    let render_mod = |mod_cutoff: bool, mod_res: bool| {
        let src = NodeId::new(1);
        let flt = NodeId::new(2);
        let lfo = NodeId::new(3);
        let out = NodeId::new(4);
        let mut builder = GraphIr::builder()
            .node(
                src,
                IrNodeKind::Saw {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                flt,
                IrNodeKind::MultimodeFilter {
                    settings: MultimodeFilterSettings {
                        cutoff: Hertz::new(800.0).unwrap(),
                        resonance: NormalizedValue::new(0.3).unwrap(),
                        ..default_settings()
                    },
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (src, PortId::FIRST),
                (flt, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (flt, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            );
        if mod_cutoff || mod_res {
            builder = builder.node(
                lfo,
                IrNodeKind::Lfo {
                    rate: Hertz::new(6.0).unwrap(),
                    waveform: LfoWaveform::Sine,
                    depth: NormalizedValue::FULL,
                    phase_offset: PhaseOffset::new(0.0).unwrap(),
                    polarity: LfoPolarity::Bipolar,
                    restart_on_assignment: false,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Global,
            );
        }
        if mod_cutoff {
            builder = builder.modulate(
                (lfo, PortId::FIRST),
                (flt, parameters::FILTER_CUTOFF),
                ModulationDepth::new(ModulationUnit::Semitones, 24.0).unwrap(),
            );
        }
        if mod_res {
            builder = builder.modulate(
                (lfo, PortId::FIRST),
                (flt, parameters::FILTER_RESONANCE),
                ModulationDepth::new(ModulationUnit::Normalized, 0.5).unwrap(),
            );
        }
        let plan = compile(&builder.build().unwrap(), &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let (_, mut r) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let frames = 512;
        let mut rendered = vec![0.0_f32; frames * 2];
        r.render(
            AudioBlockMut::new(&mut rendered, frames, ChannelLayout::Stereo).unwrap(),
            TimedEvents::EMPTY,
        )
        .unwrap();
        rendered
    };

    let base = render_mod(false, false);
    let cutoff_only = render_mod(true, false);
    let res_only = render_mod(false, true);
    let max_diff = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f32, f32::max)
    };
    assert!(
        max_diff(&base, &cutoff_only) > 0.05,
        "FILTER_CUTOFF Mod Matrix route must independently alter output"
    );
    assert!(
        max_diff(&base, &res_only) > 0.01,
        "FILTER_RESONANCE Mod Matrix route must independently alter output"
    );

    // 4. Engine-level Voice-scope KEYBOARD_KEY delivery: sending NoteOn for C4 (60)
    // vs C6 (84) through render_offline must shift MultimodeFilter's key-tracked cutoff.
    let render_voice_key = |key: MidiNote| {
        let src = NodeId::new(10);
        let env = NodeId::new(11);
        let flt = NodeId::new(12);
        let amp = NodeId::new(13);
        let out = NodeId::new(14);
        let ir = GraphIr::builder()
            .node(
                src,
                IrNodeKind::Saw {
                    frequency: Hertz::new(1_500.0).unwrap(),
                    amplitude: Amplitude::new(0.5).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                env,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    shaping: crate::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(
                flt,
                IrNodeKind::MultimodeFilter {
                    settings: MultimodeFilterSettings {
                        cutoff: Hertz::new(500.0).unwrap(),
                        key_tracking: NormalizedValue::FULL,
                        ..default_settings()
                    },
                },
                ExecutionScope::Voice,
            )
            .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (src, PortId::FIRST),
                (flt, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (flt, PortId::FIRST),
                (amp, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (env, PortId::FIRST),
                (amp, crate::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (amp, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(1),
                    simultaneous_holds: EventCount::NONE,
                }],
                held_notes: HeldNoteCount::measured(1),
                ..PlanDeclarations::default()
            })
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let slot = plan.resolve_note(env).unwrap();
        let events = [OfflineEvent::new(
            SampleTime::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
            },
        )];
        render_offline(plan, FrameCount::new(512), PlanPosition::ZERO, &events).unwrap()
    };
    let voice_c4 = render_voice_key(MidiNote::C4);
    let voice_c6 = render_voice_key(MidiNote::new(84).unwrap());
    let rms = |buf: &[f32]| -> f32 {
        let sq: f64 = buf[256..]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        (sq / (buf.len() - 256) as f64).sqrt() as f32
    };
    assert!(
        rms(&voice_c6) > rms(&voice_c4) * 3.0,
        "engine VOICE_KEY delivery must raise filter cutoff at C6: c4={}, c6={}",
        rms(&voice_c4),
        rms(&voice_c6)
    );

    // 5. Kernel-level ControlIndex::RESET clears integrator state and returns key to C4.
    let prepared_node = PreparedNode::MultimodeFilter(
        PreparedMultimodeFilter::new(
            MultimodeFilterSettings {
                cutoff: Hertz::new(500.0).unwrap(),
                resonance: NormalizedValue::new(0.9).unwrap(),
                key_tracking: NormalizedValue::FULL,
                ..default_settings()
            },
            rate,
        )
        .unwrap(),
    );
    let mut node_state = NodeState::initial(&prepared_node);
    let impulse = [1.0_f32; 64];
    let key_ev = [TimedControl::parameter(
        QuantumOffset::ZERO,
        KEYBOARD_KEY,
        ParameterValue::saturating(84.0 / 127.0),
    )];
    let mut inputs_a = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs_a[0] = InputBuffer::Patched(&impulse);
    let mut out_a = [0.0_f32; 64];
    kernels::multimode_filter(
        &prepared_node,
        &mut node_state,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: Default::default(),
            out: &mut out_a,
            channels: ChannelLayout::Mono,
            inputs: inputs_a,
            timeline: QuantumTimeline::linear(None),
            controls: &key_ev,
            ramps: &[],
            samples: &[],
            scripts: crate::script::ScriptResources::default(),
            history: &mut [],
        },
    );
    assert!(out_a.iter().any(|&v| v.abs() > 0.1));

    // Sending RESET + zero input must produce exact silence immediately (cleared integrators)
    // and restore key_number to C4 (60.0).
    let silence = [0.0_f32; 64];
    let reset_ev = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ONE,
    )];
    let mut inputs_reset = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs_reset[0] = InputBuffer::Patched(&silence);
    let mut out_reset = [0.0_f32; 64];
    kernels::multimode_filter(
        &prepared_node,
        &mut node_state,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: Default::default(),
            out: &mut out_reset,
            channels: ChannelLayout::Mono,
            inputs: inputs_reset,
            timeline: QuantumTimeline::linear(None),
            controls: &reset_ev,
            ramps: &[],
            samples: &[],
            scripts: crate::script::ScriptResources::default(),
            history: &mut [],
        },
    );
    assert!(
        out_reset.iter().all(|&v| v == 0.0),
        "RESET must clear filter integrators immediately"
    );
    assert!(matches!(
        node_state,
        NodeState::MultimodeFilter(s) if (s.key_number - 60.0).abs() < 1e-6
    ));
}

#[test]
fn static_block_and_cached_coefficients_are_bit_identical_to_per_sample_frame() {
    let rate = SampleRate::new(48_000.0).unwrap();
    let mut input = [0.0_f32; 64];
    for (i, sample) in input.iter_mut().enumerate() {
        *sample = if i % 7 == 0 {
            0.0
        } else {
            ((i as f32 * 0.37).sin()) * 0.85
        };
    }

    for model in [
        FilterModel::Standard,
        FilterModel::Fluid,
        FilterModel::Screamer,
        FilterModel::Acid,
        FilterModel::Karlsen,
    ] {
        for mode in [
            FilterMode::Lowpass,
            FilterMode::Highpass,
            FilterMode::Bandpass,
            FilterMode::Notch,
            FilterMode::Peak,
            FilterMode::LowShelf,
            FilterMode::HighShelf,
        ] {
            for drive in [0.5_f32, 1.0, 2.5] {
                let settings = MultimodeFilterSettings {
                    model,
                    mode,
                    cutoff: Hertz::new(920.0).unwrap(),
                    resonance: NormalizedValue::new(0.45).unwrap(),
                    key_tracking: NormalizedValue::new(0.75).unwrap(),
                    drive: crate::quantities::Gain::new(drive).unwrap(),
                    morph: NormalizedValue::new(0.62).unwrap(),
                    envelope_amount: crate::controller::BipolarValue::new(0.5).unwrap(),
                    cutoff_mod: crate::controller::BipolarValue::new(0.8).unwrap(),
                    ..default_settings()
                };
                let prepared = PreparedMultimodeFilter::new(settings, rate).unwrap();
                let mut ref_state = MultimodeFilterState::initial();
                let mut blk_state = MultimodeFilterState::initial();
                ref_state.set_normalized_key(72.0 / 127.0);
                blk_state.set_normalized_key(72.0 / 127.0);

                let cutoff_cv = 0.25_f32;
                let res_cv = 0.1_f32;
                let mut ref_out = [0.0_f32; 64];
                for i in 0..64 {
                    ref_out[i] = ref_state.frame(
                        &prepared,
                        MultimodeFilterFrameInputs {
                            input: input[i],
                            cutoff_hz: 1100.0,
                            resonance: 0.4,
                            cutoff_cv,
                            res_cv,
                            glide_semitones: 0.0,
                        },
                    );
                }

                let mut blk_out = [0.0_f32; 64];
                blk_state.render_static_block(
                    &prepared,
                    crate::voice::filter::StaticFilterControls {
                        cutoff_hz: 1100.0,
                        resonance: 0.4,
                        cutoff_cv,
                        res_cv,
                    },
                    Some(&input),
                    &mut blk_out,
                );

                for i in 0..64 {
                    assert_eq!(
                        blk_out[i].to_bits(),
                        ref_out[i].to_bits(),
                        "{model:?}/{mode:?}/drive={drive} sample[{i}] drifted"
                    );
                }
                assert_eq!(blk_state, ref_state);
            }
        }
    }
}
