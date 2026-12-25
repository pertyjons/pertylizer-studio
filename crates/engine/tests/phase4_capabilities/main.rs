//! Track B Phase 4 falsifier tests for core `perty_engine` capabilities (B1, B2, B4).

use perty_engine::{
    compile::{RenderConfig, compile},
    inserts::{ModalResonatorSettings, NodeVoiceCount},
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    offline::render_offline,
    profile::HostProfile,
    quantities::{ChannelLayout, Hertz, MidiNote, NormalizedValue, SampleRate},
    time::{FrameCount, PlanPosition},
    tuning::{PreparedTuning, TuningTable},
};

fn dft_mag_hann(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    let n = samples.len();
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / n as f64).cos());
        let ang = std::f64::consts::TAU * freq_hz * i as f64 / sr_hz;
        re += f64::from(s) * w * ang.cos();
        im += f64::from(s) * w * ang.sin();
    }
    re.hypot(im)
}

fn find_peak_hz(samples: &[f32], lo_hz: f64, hi_hz: f64, step_hz: f64, sr_hz: f64) -> f64 {
    let mut best_f = lo_hz;
    let mut best_m = -1.0_f64;
    let mut f = lo_hz;
    while f <= hi_hz {
        let m = dft_mag_hann(samples, f, sr_hz);
        if m > best_m {
            best_m = m;
            best_f = f;
        }
        f += step_hz;
    }
    let fine_lo = (best_f - step_hz).max(lo_hz);
    let fine_hi = (best_f + step_hz).min(hi_hz);
    let fine_step = step_hz * 0.05;
    f = fine_lo;
    while f <= fine_hi {
        let m = dft_mag_hann(samples, f, sr_hz);
        if m > best_m {
            best_m = m;
            best_f = f;
        }
        f += fine_step;
    }
    best_f
}

fn render_modal_resonator(
    settings: ModalResonatorSettings,
    tuning: Option<PreparedTuning>,
    rate: SampleRate,
    frames: u64,
) -> Vec<f32> {
    let mut builder = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::ModalResonator { settings },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        );
    if let Some(t) = tuning {
        builder = builder.tuning(ExecutionScope::Global, t);
    }
    let ir = builder.build().expect("modal resonator ir");
    let profile = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
        .expect("host profile");
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("compile modal resonator");
    let output = render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &[])
        .expect("render offline");
    output.as_chunks::<2>().0.iter().map(|f| f[0]).collect()
}

fn reference_rbj_modal_resonator_impulse(
    settings: ModalResonatorSettings,
    rate: SampleRate,
    frames: usize,
) -> Vec<f32> {
    // Exact pre-change RBJ TDF-II ModalResonator reference oracle (spread == 0, unit impulse at frame 0).
    assert_eq!(settings.spread, NormalizedValue::ZERO);
    let sr = rate.as_f32();
    let count = usize::from(settings.modes.as_u8()).min(16);
    let root = 440.0_f32 * 2.0_f32.powf((f32::from(settings.base_note.as_u8()) - 69.0) / 12.0);
    let brightness = settings.brightness.as_f32();
    let mix = settings.mix.as_f32();
    let mut coeff = [0.0_f32; 64];
    for i in 0..16 {
        let freq = root * ((i + 1) as f32);
        let start = i * 4;
        if freq < sr * 0.5 * 0.95 {
            let q = ((0.5 + settings.decay.as_f32() * 20.0)
                * (1.0 - i as f32 / 16.0 * (1.0 - brightness)))
                .max(0.5);
            let omega = std::f32::consts::TAU * freq / sr;
            let alpha = omega.sin() / (2.0 * q);
            let a0 = 1.0 + alpha;
            coeff[start] = alpha / a0;
            coeff[start + 1] = -alpha / a0;
            coeff[start + 2] = -2.0 * omega.cos() / a0;
            coeff[start + 3] = (1.0 - alpha) / a0;
        }
    }
    let mut mem = [0.0_f32; 32];
    let mut out = Vec::with_capacity(frames);
    for frame in 0..frames {
        let dry = if frame == 0 { 1.0_f32 } else { 0.0_f32 };
        let x = dry; // Mono Impulse widens to stereo [dry, dry], so (dry[0] + dry[1]) * 0.5 == dry.
        let mut y = 0.0_f32;
        for i in 0..count {
            let k = i * 4;
            let h = i * 2;
            let mode_out = coeff[k] * x + mem[h];
            mem[h] = 0.0 * x - coeff[k + 2] * mode_out + mem[h + 1];
            mem[h + 1] = coeff[k + 1] * x - coeff[k + 3] * mode_out;
            y += mode_out * (1.0 - i as f32 / count as f32 * (1.0 - brightness));
        }
        let wet = y / (count as f32).sqrt();
        out.push(dry * (1.0 - mix) + wet * mix);
    }
    out
}

// ============================================================================
// Phase 4a (B1): ModalResonator PreparedTuning integration
// ============================================================================
#[test]
fn b1_modal_resonator_follows_scope_prepared_tuning_and_preserves_12tet_bit_exact() {
    let rate = SampleRate::DVD_QUALITY;
    let settings = ModalResonatorSettings {
        base_note: MidiNote::new(60).unwrap(), // C4
        spread: NormalizedValue::ZERO,
        modes: NodeVoiceCount::new(4),
        decay: NormalizedValue::new(0.95).unwrap(),
        brightness: NormalizedValue::new(0.5).unwrap(),
        mix: NormalizedValue::FULL,
    };

    // 1. Untuned and explicit 12-TET PreparedTuning must be bit-for-bit identical to the
    // pre-change RBJ TDF-II reference across ordinary, low-note (MIDI 36 @ 48 kHz), and
    // high-rate (MIDI 60 @ 192 kHz) cases.
    let et12_tuning = PreparedTuning::equal_temperament().unwrap();
    for (label, note, sr, frames) in [
        ("C4 @ 48 kHz", 60, SampleRate::DVD_QUALITY, 8192_u64),
        ("C2 @ 48 kHz", 36, SampleRate::DVD_QUALITY, 4096_u64),
        (
            "C4 @ 192 kHz",
            60,
            SampleRate::new(192_000.0).unwrap(),
            4096_u64,
        ),
    ] {
        let case_settings = ModalResonatorSettings {
            base_note: MidiNote::new(note).unwrap(),
            ..settings
        };
        let expected = reference_rbj_modal_resonator_impulse(case_settings, sr, frames as usize);
        let untuned = render_modal_resonator(case_settings, None, sr, frames);
        let et12 = render_modal_resonator(case_settings, Some(et12_tuning.clone()), sr, frames);
        assert_eq!(
            untuned, expected,
            "Untuned ModalResonator ({label}) must stay bit-exact with pre-change RBJ reference"
        );
        assert_eq!(
            et12, expected,
            "Explicit 12-TET ModalResonator ({label}) must stay bit-exact with pre-change RBJ reference"
        );
    }
    let et12 = render_modal_resonator(settings, Some(et12_tuning), rate, 8192);
    let peak_12tet = find_peak_hz(&et12, 200.0, 350.0, 1.0, f64::from(rate.as_f32()));
    assert!(
        (peak_12tet - 261.63).abs() < 2.0,
        "12-TET C4 fundamental should peak near 261.63 Hz, got {peak_12tet:.2} Hz"
    );

    // 2. Custom tuning mapping MIDI 60 -> 500.0 Hz shifts fundamental peak to 500.0 Hz.
    let mut custom_freqs = [Hertz::A4; 128];
    custom_freqs[60] = Hertz::new(500.0).unwrap();
    let custom_tuning = PreparedTuning::from_frequencies(custom_freqs).unwrap();
    let custom = render_modal_resonator(settings, Some(custom_tuning), rate, 8192);
    let peak_custom = find_peak_hz(&custom, 200.0, 650.0, 1.0, f64::from(rate.as_f32()));
    assert!(
        (peak_custom - 500.0).abs() < 2.0,
        "Custom 500 Hz tuning must shift ModalResonator fundamental to 500 Hz, got {peak_custom:.2} Hz"
    );
    let mag_500 = dft_mag_hann(&custom, 500.0, f64::from(rate.as_f32()));
    let mag_261 = dft_mag_hann(&custom, 261.63, f64::from(rate.as_f32()));
    assert!(
        mag_500 > mag_261 * 20.0,
        "Custom 500 Hz peak ({mag_500:.4}) must strongly dominate 12-TET C4 ({mag_261:.4})"
    );

    // 3. 19-TET microtonal table shifts MIDI 60 to 440 * 2^(-9/19) ≈ 316.92 Hz.
    let et19_table = TuningTable::equal_temperament_19();
    let et19_tuning = PreparedTuning::prepare(&et19_table).unwrap();
    let expected_et19_hz = f64::from(
        et19_tuning
            .frequency_of(MidiNote::new(60).unwrap())
            .as_f32(),
    );
    let et19 = render_modal_resonator(settings, Some(et19_tuning), rate, 8192);
    let peak_et19 = find_peak_hz(&et19, 240.0, 400.0, 1.0, f64::from(rate.as_f32()));
    assert!(
        (peak_et19 - expected_et19_hz).abs() < 2.0,
        "19-TET C4 fundamental should peak near {expected_et19_hz:.2} Hz, got {peak_et19:.2} Hz"
    );

    // 4. Custom tuning frequency above Nyquist (30,000 Hz @ 48 kHz) stays finite and silent.
    let mut hi_freqs = [Hertz::new(30_000.0).unwrap(); 128];
    hi_freqs[60] = Hertz::new(30_000.0).unwrap();
    let hi_tuning = PreparedTuning::from_frequencies(hi_freqs).unwrap();
    let hi = render_modal_resonator(settings, Some(hi_tuning), rate, 512);
    assert!(
        hi.iter().all(|&v| v.is_finite() && v == 0.0),
        "Above-Nyquist custom tuning must produce finite silence"
    );

    // 5. Sub-20 Hz custom tuning (e.g. 1.01 Hz, where f32 biquad poles would round unstable)
    // must be explicitly refused during compilation rather than producing unstable amplification.
    let mut sub_freqs = [Hertz::A4; 128];
    sub_freqs[60] = Hertz::new(1.01).unwrap();
    let sub_tuning = PreparedTuning::from_frequencies(sub_freqs).unwrap();
    let sub_ir = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Impulse {
                position: PlanPosition::ZERO,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::ModalResonator { settings },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Global, sub_tuning)
        .build()
        .expect("sub-20 Hz ir");
    let profile = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo).unwrap();
    let sub_err = compile(&sub_ir, &RenderConfig::new(profile))
        .into_plan()
        .expect_err("ModalResonator must reject custom tuning root below 20 Hz (1.01 Hz)");
    let sub_msg = sub_err.to_string();
    assert!(
        sub_msg.contains("base_note tuned frequency (minimum 20 Hz)"),
        "Sub-20 Hz tuned frequency refusal must identify tuned frequency and 20 Hz minimum, got: {sub_msg}"
    );

    // 6. Minimum accepted custom tuning (20.0 Hz) remains strictly bounded over 2 s at 48 & 192 kHz,
    // and low-frequency custom tuning at 192 kHz (22.0 Hz) preserves exact modal pitch (no f32 detuning).
    let mut lo_freqs = [Hertz::A4; 128];
    lo_freqs[60] = Hertz::new(20.0).unwrap();
    let lo_tuning = PreparedTuning::from_frequencies(lo_freqs).unwrap();
    let lo_settings = ModalResonatorSettings {
        spread: NormalizedValue::FULL,
        modes: NodeVoiceCount::new(16),
        decay: NormalizedValue::FULL,
        ..settings
    };
    for sr in [SampleRate::DVD_QUALITY, SampleRate::new(192_000.0).unwrap()] {
        let frames = (sr.as_f32() * 2.0) as u64;
        let lo = render_modal_resonator(lo_settings, Some(lo_tuning.clone()), sr, frames);
        let peak = lo.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
        assert!(
            lo.iter().all(|v| v.is_finite()) && peak < 1.0,
            "ModalResonator at 20 Hz ({} Hz) must stay strictly bounded (peak={peak})",
            sr.as_f32()
        );
    }
    let mut f22 = [Hertz::A4; 128];
    f22[60] = Hertz::new(22.0).unwrap();
    let tuning_22 = PreparedTuning::from_frequencies(f22).unwrap();
    let settings_22 = ModalResonatorSettings {
        spread: NormalizedValue::ZERO,
        modes: NodeVoiceCount::new(4),
        decay: NormalizedValue::FULL,
        ..settings
    };
    let sr_192 = SampleRate::new(192_000.0).unwrap();
    let out_22 = render_modal_resonator(settings_22, Some(tuning_22), sr_192, 384_000);
    // Decimate 16:1 (effective 12 kHz) for fast, exact low-frequency DFT resolution.
    let decimated: Vec<f32> = out_22.iter().step_by(16).copied().collect();
    let peak_22 = find_peak_hz(&decimated, 16.0, 28.0, 0.25, 12_000.0);
    assert!(
        (peak_22 - 22.0).abs() < 0.25,
        "ModalResonator 22 Hz @ 192 kHz must preserve exact pitch rather than detuning to ~19.7 Hz (got {peak_22:.2} Hz)"
    );

    // 7. Custom low-mid frequency (101.25 Hz @ 48 kHz, max decay) also stays pitch-accurate
    // on the TPT SVF path without f32 RBJ denominator drift.
    let mut f101 = [Hertz::A4; 128];
    f101[60] = Hertz::new(101.25).unwrap();
    let tuning_101 = PreparedTuning::from_frequencies(f101).unwrap();
    let out_101 = render_modal_resonator(settings_22, Some(tuning_101), rate, 48_000);
    let decimated_101: Vec<f32> = out_101.iter().step_by(4).copied().collect();
    let peak_101 = find_peak_hz(&decimated_101, 99.0, 103.5, 0.1, 12_000.0);
    assert!(
        (peak_101 - 101.25).abs() < 0.05,
        "ModalResonator 101.25 Hz @ 48 kHz must stay within 0.05 Hz (got {peak_101:.4} Hz)"
    );
}

// ============================================================================
// Phase 4b (B2): Global plan-migration expansion across Stage 9–11 inserts
// ============================================================================
#[cfg(feature = "simulated-ingress")]
mod phase4b_global_migration;

// ============================================================================
// Phase 4c (B4): Sampler native stereo outputs (`out_l`/`out_r`) & `loop_crossfade`
// ============================================================================
mod phase4c_sampler_capabilities;
