//! Executable criteria tests for the native V2 `Oscillator` DSP and preparation.

use crate::compile::{RenderConfig, compile};
use crate::controller::BipolarValue;
use crate::diagnostics::{CompileError, PreparationFault};
use crate::dsp::Phase;
use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use crate::profile::HostProfile;
use crate::quantities::{
    ChannelLayout, Gain, Hertz, NormalizedValue, PitchCents, SampleRate, Seconds, Semitones,
};
use crate::render::{AudioBlockMut, Renderer, TimedEvents};
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor};
use crate::voice::oscillator::{
    DSF_ROLLOFF, MINBLEP_LEN, MINBLEP_OVERSAMPLING, MINBLEP_TABLE, OscillatorFrameInputs,
    dsf_sawtooth, minblep_residual,
};
use crate::voice::{
    OscillatorAntiAlias, OscillatorFmMode, OscillatorSettings, OscillatorState,
    OscillatorUnisonCount, OscillatorWaveform, PreparedOscillator, VoiceNoiseSeed,
};

fn default_settings() -> OscillatorSettings {
    OscillatorSettings {
        waveform: OscillatorWaveform::Sine,
        frequency: Hertz::A4,
        detune: PitchCents::ZERO,
        octave: Semitones::ZERO,
        pulse_width: NormalizedValue::new(0.5).unwrap(),
        level: Gain::UNITY,
        phase: NormalizedValue::ZERO,
        fm_mode: OscillatorFmMode::Exponential,
        fm_amount: BipolarValue::MAX,
        unison_voices: OscillatorUnisonCount::ONE,
        unison_detune: PitchCents::new(10.0).unwrap(),
        unison_spread: NormalizedValue::new(0.5).unwrap(),
        unison_phase_random: NormalizedValue::ZERO,
        cross_mod_amount: NormalizedValue::ZERO,
        anti_alias: OscillatorAntiAlias::PolyBlep,
        glide_time: Seconds::ZERO,
        seed: VoiceNoiseSeed::from_identity(1),
    }
}

fn render_mono(settings: OscillatorSettings, frames: usize) -> Vec<f32> {
    let rate = SampleRate::new(44_100.0).unwrap();
    let prepared =
        PreparedOscillator::new(settings, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut state = OscillatorState::initial(settings);
    state.trigger(settings);
    (0..frames)
        .map(|_| state.frame(&prepared, OscillatorFrameInputs::default())[0])
        .collect()
}

fn render_graph(ir: &GraphIr, frames: usize) -> Vec<f32> {
    let profile = HostProfile::harness(
        SampleRate::new(44_100.0).unwrap(),
        FrameCount::new(frames as u64),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let plan = compile(ir, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let (_, mut renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap();
    let mut rendered = vec![0.0_f32; frames * 2];
    renderer
        .render(
            AudioBlockMut::new(&mut rendered, frames, ChannelLayout::Stereo).unwrap(),
            TimedEvents::EMPTY,
        )
        .unwrap();
    rendered
}

/// Measure total DFT power outside harmonic bins `k * bin0` (non-harmonic / aliased power)
/// relative to fundamental + harmonic power over a Hann-windowed power-of-two block.
fn alias_energy_ratio(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let n = samples.len();
    let mut windowed = Vec::with_capacity(n);
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
        windowed.push(f64::from(s) * w);
    }
    let half = n / 2;
    let bin_hz = sample_rate / n as f64;
    let mut harmonic_power = 0.0_f64;
    let mut alias_power = 0.0_f64;
    for k in 1..half {
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        let step = std::f64::consts::TAU * k as f64 / n as f64;
        for (i, &x) in windowed.iter().enumerate() {
            let angle = step * i as f64;
            re += x * angle.cos();
            im -= x * angle.sin();
        }
        let power = re * re + im * im;
        let bin_freq = k as f64 * bin_hz;
        let nearest_harmonic = (bin_freq / freq_hz).round().max(1.0);
        let dist_bins = (bin_freq - nearest_harmonic * freq_hz).abs() / bin_hz;
        if dist_bins <= 2.5 {
            harmonic_power += power;
        } else {
            alias_power += power;
        }
    }
    alias_power / harmonic_power.max(1e-30)
}

#[test]
fn compile_time_minblep_is_causal_minimum_phase_and_suppresses_sawtooth_aliasing() {
    // 1. Causal minimum-phase step properties: starts near 0, ends at 1.0, peaks early
    // (well before the midpoint), concentrates >95% of its impulse energy in the first
    // half (whereas a symmetric linear-phase step splits energy 50/50 around midpoint),
    // and breaks midpoint antisymmetry `B(1-t) = 1 - B(t)`.
    assert!(
        MINBLEP_TABLE[0].abs() < 0.05,
        "step start must be near 0, got {}",
        MINBLEP_TABLE[0]
    );
    assert!((MINBLEP_TABLE[MINBLEP_LEN - 1] - 1.0).abs() < 1e-6);

    let mut first_half_energy = 0.0_f64;
    let mut total_energy = 0.0_f64;
    let mut peak_idx = 0_usize;
    let mut peak_val = 0.0_f64;
    let half = MINBLEP_LEN / 2;
    for i in 1..MINBLEP_LEN {
        let diff = f64::from(MINBLEP_TABLE[i] - MINBLEP_TABLE[i - 1]);
        let e = diff * diff;
        total_energy += e;
        if i <= half {
            first_half_energy += e;
        }
        if diff.abs() > peak_val {
            peak_val = diff.abs();
            peak_idx = i;
        }
    }
    assert!(
        first_half_energy / total_energy > 0.95,
        "minimum-phase impulse must concentrate energy in the first half (share = {:.3})",
        first_half_energy / total_energy
    );
    assert!(
        peak_idx < MINBLEP_LEN / 3,
        "minimum-phase impulse must peak early (peak_idx = {peak_idx}, len = {MINBLEP_LEN})"
    );
    let q = MINBLEP_LEN / 4;
    let symmetry_err = (MINBLEP_TABLE[q] + MINBLEP_TABLE[MINBLEP_LEN - 1 - q] - 1.0).abs();
    assert!(
        symmetry_err > 0.25,
        "MinBLEP must not be a symmetric linear-phase step (symmetry_err = {symmetry_err:.3})"
    );
    // Verify multi-cycle overlap at high frequency (`period = 1 / 0.35 = 2.86 < 8` samples):
    // overlapping tails must contribute measurably beyond the single current cycle.
    let dt_hf = 0.35_f32;
    let d0 = 0.05_f32 / dt_hf;
    let pos0 = (d0 / 8.0) * (MINBLEP_LEN - 1) as f32;
    let idx0 = pos0 as usize;
    let frac0 = pos0 - idx0 as f32;
    let single_cycle =
        (MINBLEP_TABLE[idx0] * (1.0 - frac0) + MINBLEP_TABLE[idx0 + 1] * frac0) - 1.0;
    let hf_res = minblep_residual(0.05, dt_hf);
    assert!(hf_res.is_finite());
    assert!(
        (hf_res - single_cycle).abs() > 0.05,
        "multi-cycle overlap must accumulate prior tails: hf_res={hf_res}, single={single_cycle}"
    );
    const {
        assert!(MINBLEP_OVERSAMPLING >= 32);
    }

    // 2. Spectral falsifier: at an inharmonic high pitch (3317 Hz @ 44.1 kHz), both
    // PolyBLEP and MinBLEP must substantially suppress aliasing energy relative to Raw,
    // and MinBLEP must suppress aliasing even more strongly than PolyBLEP.
    let mut raw_s = default_settings();
    raw_s.waveform = OscillatorWaveform::Sawtooth;
    raw_s.frequency = Hertz::new(3317.0).unwrap();
    raw_s.anti_alias = OscillatorAntiAlias::Raw;

    let mut poly_s = raw_s;
    poly_s.anti_alias = OscillatorAntiAlias::PolyBlep;
    let mut min_s = raw_s;
    min_s.anti_alias = OscillatorAntiAlias::MinBlep;

    let raw_samples = render_mono(raw_s, 1024);
    let poly_samples = render_mono(poly_s, 1024);
    let min_samples = render_mono(min_s, 1024);
    let min_mean =
        min_samples.iter().map(|&x| f64::from(x)).sum::<f64>() / min_samples.len() as f64;
    assert!(
        min_mean.abs() < 0.01,
        "DC-compensated MinBLEP sawtooth must stay centered near zero (mean = {min_mean:.5})"
    );
    let raw_ratio = alias_energy_ratio(&raw_samples, 3317.0, 44_100.0);
    let poly_ratio = alias_energy_ratio(&poly_samples, 3317.0, 44_100.0);
    let min_ratio = alias_energy_ratio(&min_samples, 3317.0, 44_100.0);
    assert!(
        poly_ratio < raw_ratio * 0.25,
        "PolyBLEP must suppress aliasing: raw={raw_ratio:.6}, poly={poly_ratio:.6}"
    );
    assert!(
        min_ratio < poly_ratio * 0.5,
        "MinBLEP must suppress aliasing beyond PolyBLEP: poly={poly_ratio:.6}, min={min_ratio:.6}"
    );

    // 3. Multi-cycle overlap regime (10 kHz @ 44.1 kHz => period 4.41 < 8 samples):
    // verify DC compensation and aliasing suppression still hold when tails overlap.
    let mut hf_min = min_s;
    hf_min.frequency = Hertz::new(10_000.0).unwrap();
    let mut hf_poly = poly_s;
    hf_poly.frequency = Hertz::new(10_000.0).unwrap();
    let hf_min_samples = render_mono(hf_min, 1024);
    let hf_min_mean =
        hf_min_samples.iter().map(|&x| f64::from(x)).sum::<f64>() / hf_min_samples.len() as f64;
    assert!(
        hf_min_mean.abs() < 0.02,
        "overlapping MinBLEP sawtooth must stay zero-DC (mean = {hf_min_mean:.5})"
    );
    let hf_min_ratio = alias_energy_ratio(&hf_min_samples, 10_000.0, 44_100.0);
    let hf_poly_ratio = alias_energy_ratio(&render_mono(hf_poly, 1024), 10_000.0, 44_100.0);
    assert!(
        hf_min_ratio < hf_poly_ratio * 0.5,
        "overlapping MinBLEP must outperform PolyBLEP at 10 kHz: poly={hf_poly_ratio:.6}, min={hf_min_ratio:.6}"
    );
}

#[test]
fn triangle_polyblamp_rounds_corners_at_zero_and_half_without_distorting_linear_segments() {
    let rate = SampleRate::new(44_100.0).unwrap();
    let mut blamp_s = default_settings();
    blamp_s.waveform = OscillatorWaveform::Triangle;
    blamp_s.frequency = Hertz::new(2205.0).unwrap(); // dt = 0.05 exact
    blamp_s.anti_alias = OscillatorAntiAlias::PolyBlep;

    let mut raw_s = blamp_s;
    raw_s.anti_alias = OscillatorAntiAlias::Raw;

    let eval_at = |mut settings: OscillatorSettings, phase: f32| {
        settings.phase = NormalizedValue::new(phase).unwrap();
        let p = PreparedOscillator::new(settings, rate, crate::voice::PreparedPitchGlide::SNAP)
            .unwrap();
        let mut st = OscillatorState::initial(settings);
        st.trigger(settings);
        st.frame(&p, OscillatorFrameInputs::default())[0]
    };

    // Trough at p = 0.0: naive is -1.0; PolyBLAMP rounds upward by 8 * dt / 6.
    let dt = 2205.0_f32 / 44_100.0_f32;
    let expected_corner_shift = 8.0 * dt / 6.0;
    let raw_trough = eval_at(raw_s, 0.0);
    let blamp_trough = eval_at(blamp_s, 0.0);
    assert!((raw_trough - (-1.0)).abs() < 1e-6);
    assert!(
        ((blamp_trough - raw_trough) - expected_corner_shift).abs() < 1e-5,
        "trough shift = {}, expected {expected_corner_shift}",
        blamp_trough - raw_trough
    );

    // Peak at p = 0.5: naive is +1.0; PolyBLAMP rounds downward by 8 * dt / 6.
    let raw_peak = eval_at(raw_s, 0.5);
    let blamp_peak = eval_at(blamp_s, 0.5);
    assert!((raw_peak - 1.0).abs() < 1e-6);
    assert!(
        ((raw_peak - blamp_peak) - expected_corner_shift).abs() < 1e-5,
        "peak shift = {}, expected {expected_corner_shift}",
        raw_peak - blamp_peak
    );

    // Linear segment midpoints p = 0.25 and p = 0.75 (far from corners for dt = 0.05)
    // must remain completely untouched (zero bump).
    for linear_phase in [0.25_f32, 0.75_f32] {
        let raw_mid = eval_at(raw_s, linear_phase);
        let blamp_mid = eval_at(blamp_s, linear_phase);
        assert!(
            (blamp_mid - raw_mid).abs() < 1e-7,
            "linear segment at phase {linear_phase} was altered: raw={raw_mid}, blamp={blamp_mid}"
        );
    }

    // Spectral falsifier: PolyBLAMP reduces triangle aliasing at high frequency.
    let mut hf_raw = raw_s;
    hf_raw.frequency = Hertz::new(4127.0).unwrap();
    let mut hf_blamp = hf_raw;
    hf_blamp.anti_alias = OscillatorAntiAlias::PolyBlep;
    let r_raw = alias_energy_ratio(&render_mono(hf_raw, 1024), 4127.0, 44_100.0);
    let r_blamp = alias_energy_ratio(&render_mono(hf_blamp, 1024), 4127.0, 44_100.0);
    assert!(
        r_blamp < r_raw * 0.25,
        "PolyBLAMP must suppress triangle aliasing: raw={r_raw:.6}, blamp={r_blamp:.6}"
    );
}

#[test]
fn dsf_sawtooth_matches_direct_harmonic_sum_and_stays_band_limited() {
    let a = DSF_ROLLOFF;
    for n in [1_u32, 3, 12, 40] {
        let scale = (1.0 - a * a) / (1.0 - a.powi(n as i32 + 1));
        for step in 0..64 {
            let p = step as f32 / 64.0;
            let closed = dsf_sawtooth(Phase::new(p), n, a);
            let theta = f64::from(p) * std::f64::consts::TAU;
            let mut direct = 0.0_f64;
            let mut amp = 1.0_f64;
            for k in 1..=n {
                direct += amp * (f64::from(k) * theta).sin();
                amp *= f64::from(a);
            }
            let expected = (direct * f64::from(scale)) as f32;
            assert!(
                (closed - expected).abs() < 1e-4,
                "n={n}, p={p}: closed={closed} vs direct={expected}"
            );
        }
    }

    // Independent peak calibration check (without recomputing `scale`):
    // N = 1 is an exact unit-amplitude sine (peak 1.0) and large N also converges to peak 1.0.
    let peak_for = |n: u32| -> f32 {
        (0..1024)
            .map(|i| dsf_sawtooth(Phase::new(i as f32 / 1024.0), n, a).abs())
            .fold(0.0_f32, f32::max)
    };
    assert!(
        (peak_for(1) - 1.0).abs() < 1e-3,
        "DSF N=1 must have unit peak, got {}",
        peak_for(1)
    );
    assert!(
        (peak_for(100) - 1.0).abs() < 1e-2,
        "DSF large-N must converge to unit peak, got {}",
        peak_for(100)
    );

    // Spectral falsifier: DsfSaw has negligible aliasing energy even at high pitch.
    let mut dsf = default_settings();
    dsf.waveform = OscillatorWaveform::DsfSaw;
    dsf.frequency = Hertz::new(3317.0).unwrap();
    let dsf_ratio = alias_energy_ratio(&render_mono(dsf, 1024), 3317.0, 44_100.0);
    assert!(
        dsf_ratio < 1e-4,
        "closed-form DSF sawtooth must stay band-limited: ratio={dsf_ratio:.8}"
    );
}

#[test]
fn all_six_waveforms_are_distinct_and_finite() {
    let mut renders = Vec::new();
    for waveform in OscillatorWaveform::ALL {
        let mut s = default_settings();
        s.waveform = waveform;
        if waveform == OscillatorWaveform::Pulse {
            s.pulse_width = NormalizedValue::new(0.25).unwrap();
        }
        let audio = render_mono(s, 512);
        assert!(audio.iter().all(|v| v.is_finite()), "{waveform:?}");
        assert!(audio.iter().any(|v| v.abs() > 0.2), "{waveform:?}");
        renders.push((waveform, audio));
    }
    for i in 0..renders.len() {
        for j in (i + 1)..renders.len() {
            assert_ne!(
                renders[i].1, renders[j].1,
                "{:?} and {:?} must differ",
                renders[i].0, renders[j].0
            );
        }
    }
}

#[test]
fn pulse_width_changes_duty_cycle() {
    let mut narrow = default_settings();
    narrow.waveform = OscillatorWaveform::Pulse;
    narrow.pulse_width = NormalizedValue::new(0.1).unwrap();
    narrow.anti_alias = OscillatorAntiAlias::Raw;

    let mut wide = narrow;
    wide.pulse_width = NormalizedValue::new(0.9).unwrap();

    let n_audio = render_mono(narrow, 4410);
    let w_audio = render_mono(wide, 4410);
    let n_pos = n_audio.iter().filter(|&&v| v > 0.0).count();
    let w_pos = w_audio.iter().filter(|&&v| v > 0.0).count();
    assert!(w_pos > n_pos * 5, "narrow={n_pos}, wide={w_pos}");
}

#[test]
fn frequency_octave_detune_and_phase_follow_exact_laws() {
    let rate = SampleRate::new(44_100.0).unwrap();

    // Octave +12 matches frequency 880 Hz at reference A4.
    let mut oct = default_settings();
    oct.octave = Semitones::new(12.0).unwrap();
    let mut freq = default_settings();
    freq.frequency = Hertz::new(880.0).unwrap();
    let a = render_mono(oct, 256);
    let b = render_mono(freq, 256);
    for (lhs, rhs) in a.iter().zip(&b) {
        assert!((lhs - rhs).abs() < 1e-6);
    }

    // Detune +100 cents matches octave +1 semitone.
    let mut det = default_settings();
    det.detune = PitchCents::new(100.0).unwrap();
    let mut semi = default_settings();
    semi.octave = Semitones::new(1.0).unwrap();
    let da = render_mono(det, 256);
    let db = render_mono(semi, 256);
    for (lhs, rhs) in da.iter().zip(&db) {
        assert!((lhs - rhs).abs() < 1e-6);
    }

    // Phase offset 0.25 shifts sine(0)=0 to sine(pi/2)=1.0 on frame 0.
    let mut phased = default_settings();
    phased.phase = NormalizedValue::new(0.25).unwrap();
    let prepared =
        PreparedOscillator::new(phased, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut state = OscillatorState::initial(phased);
    state.trigger(phased);
    let first = state.frame(&prepared, OscillatorFrameInputs::default())[0];
    assert!((first - 1.0).abs() < 1e-6, "got {first}");
}

#[test]
fn fm_modes_cross_mod_pm_pwm_and_hard_sync_affect_output() {
    let rate = SampleRate::new(44_100.0).unwrap();

    // Exponential vs linear FM.
    let mut exp_s = default_settings();
    exp_s.fm_mode = OscillatorFmMode::Exponential;
    exp_s.fm_amount = BipolarValue::new(0.5).unwrap();
    let mut lin_s = exp_s;
    lin_s.fm_mode = OscillatorFmMode::Linear;
    let p_exp =
        PreparedOscillator::new(exp_s, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let p_lin =
        PreparedOscillator::new(lin_s, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st_exp = OscillatorState::initial(exp_s);
    let mut st_lin = OscillatorState::initial(lin_s);
    let fm_inputs = OscillatorFrameInputs {
        fm: 0.5,
        ..OscillatorFrameInputs::default()
    };
    let exp_out: Vec<f32> = (0..256)
        .map(|_| st_exp.frame(&p_exp, fm_inputs)[0])
        .collect();
    let lin_out: Vec<f32> = (0..256)
        .map(|_| st_lin.frame(&p_lin, fm_inputs)[0])
        .collect();
    assert_ne!(exp_out, lin_out);

    // Cross-modulation: cross_mod_amount > 0 with nonzero cross_mod input shifts frequency.
    let mut xmod_off = default_settings();
    xmod_off.cross_mod_amount = NormalizedValue::ZERO;
    let mut xmod_on = default_settings();
    xmod_on.cross_mod_amount = NormalizedValue::new(0.75).unwrap();
    let p_off =
        PreparedOscillator::new(xmod_off, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let p_on =
        PreparedOscillator::new(xmod_on, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st_off = OscillatorState::initial(xmod_off);
    let mut st_on = OscillatorState::initial(xmod_on);
    let xmod_in = OscillatorFrameInputs {
        cross_mod: 0.5,
        ..OscillatorFrameInputs::default()
    };
    let out_off: Vec<f32> = (0..256).map(|_| st_off.frame(&p_off, xmod_in)[0]).collect();
    let out_on: Vec<f32> = (0..256).map(|_| st_on.frame(&p_on, xmod_in)[0]).collect();
    assert_ne!(out_off, out_on);

    // Phase modulation (PM): +0.25 turns shifts frame-0 sine from 0.0 to 1.0.
    let p_pm = PreparedOscillator::new(
        default_settings(),
        rate,
        crate::voice::PreparedPitchGlide::SNAP,
    )
    .unwrap();
    let mut st_pm = OscillatorState::initial(default_settings());
    let pm_sample = st_pm.frame(
        &p_pm,
        OscillatorFrameInputs {
            pm: 0.25,
            ..OscillatorFrameInputs::default()
        },
    )[0];
    assert!((pm_sample - 1.0).abs() < 1e-6, "got {pm_sample}");

    // Pulse width modulation (PWM): positive pwm input widens pulse duty cycle.
    let mut pulse_s = default_settings();
    pulse_s.waveform = OscillatorWaveform::Pulse;
    pulse_s.pulse_width = NormalizedValue::new(0.5).unwrap();
    pulse_s.anti_alias = OscillatorAntiAlias::Raw;
    let p_pwm =
        PreparedOscillator::new(pulse_s, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st_pwm_zero = OscillatorState::initial(pulse_s);
    let mut st_pwm_pos = OscillatorState::initial(pulse_s);
    let mut zero_pos = 0_usize;
    let mut mod_pos = 0_usize;
    for _ in 0..2048 {
        if st_pwm_zero.frame(&p_pwm, OscillatorFrameInputs::default())[0] > 0.0 {
            zero_pos += 1;
        }
        if st_pwm_pos.frame(
            &p_pwm,
            OscillatorFrameInputs {
                pwm: 0.8,
                pwm_connected: true,
                ..OscillatorFrameInputs::default()
            },
        )[0] > 0.0
        {
            mod_pos += 1;
        }
    }
    assert!(mod_pos > zero_pos + 300, "zero={zero_pos}, mod={mod_pos}");

    // Hard sync resets slave phase when master phase wraps.
    let mut slave = default_settings();
    slave.waveform = OscillatorWaveform::Sawtooth;
    slave.frequency = Hertz::new(660.0).unwrap();
    let p_slave =
        PreparedOscillator::new(slave, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st_free = OscillatorState::initial(slave);
    let mut st_sync = OscillatorState::initial(slave);
    let mut master = OscillatorState::initial(default_settings());
    let p_master = PreparedOscillator::new(
        default_settings(),
        rate,
        crate::voice::PreparedPitchGlide::SNAP,
    )
    .unwrap();
    let mut free_out = Vec::new();
    let mut sync_out = Vec::new();
    for _ in 0..512 {
        let master_phase = master.frame(&p_master, OscillatorFrameInputs::default())[3];
        free_out.push(st_free.frame(&p_slave, OscillatorFrameInputs::default())[0]);
        sync_out.push(
            st_sync.frame(
                &p_slave,
                OscillatorFrameInputs {
                    sync: master_phase,
                    sync_connected: true,
                    ..OscillatorFrameInputs::default()
                },
            )[0],
        );
    }
    assert_ne!(free_out, sync_out);
}

#[test]
fn unison_stereo_spread_and_seeded_phase_random_work_deterministically() {
    let rate = SampleRate::new(44_100.0).unwrap();
    let mut s = default_settings();
    s.waveform = OscillatorWaveform::Sawtooth;
    s.unison_voices = OscillatorUnisonCount::new(5).unwrap();
    s.unison_detune = PitchCents::new(25.0).unwrap();
    s.unison_spread = NormalizedValue::new(1.0).unwrap();
    s.unison_phase_random = NormalizedValue::new(1.0).unwrap();

    let p = PreparedOscillator::new(s, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st1 = OscillatorState::initial(s);
    let mut st2 = OscillatorState::initial(s);
    st1.trigger(s);
    st2.trigger(s);
    let mut stereo_diff = false;
    for _ in 0..256 {
        let f1 = st1.frame(&p, OscillatorFrameInputs::default());
        let f2 = st2.frame(&p, OscillatorFrameInputs::default());
        assert_eq!(f1, f2, "must be deterministic across identical seeds");
        if (f1[1] - f1[2]).abs() > 1e-4 {
            stereo_diff = true;
        }
    }
    assert!(stereo_diff, "unison_spread=1 must separate left and right");

    // Zero spread keeps left and right identical.
    let mut centered = s;
    centered.unison_spread = NormalizedValue::ZERO;
    let pc =
        PreparedOscillator::new(centered, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut stc = OscillatorState::initial(centered);
    stc.trigger(centered);
    for _ in 0..128 {
        let f = stc.frame(&pc, OscillatorFrameInputs::default());
        assert!((f[1] - f[2]).abs() < 1e-6);
    }
}

#[test]
fn oscillator_preparation_refuses_invalid_settings_by_name() {
    let profile = HostProfile::harness(
        SampleRate::new(44_100.0).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap();
    let compile_with = |settings: OscillatorSettings| {
        let osc = NodeId::new(1);
        let out = NodeId::new(2);
        let ir = GraphIr::builder()
            .node(
                osc,
                IrNodeKind::Oscillator { settings },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (osc, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap();
        compile(&ir, &RenderConfig::new(profile)).into_plan()
    };

    let mut with_glide = default_settings();
    with_glide.glide_time = Seconds::new(0.25).unwrap();
    assert!(
        compile_with(with_glide).is_ok(),
        "Stage 7 accepts non-zero per-oscillator glide_time"
    );

    let mut bad_freq = default_settings();
    bad_freq.frequency = Hertz::ZERO;
    let err = compile_with(bad_freq).unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                fault: PreparationFault::InsertRange { field: "frequency" },
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    let mut bad_level = default_settings();
    bad_level.level = Gain::new(-0.1).unwrap();
    let err = compile_with(bad_level).unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                fault: PreparationFault::InsertRange { field: "level" },
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    let mut overflow_octave = default_settings();
    overflow_octave.octave = Semitones::new(10_000.0).unwrap();
    let err = compile_with(overflow_octave).unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                fault: PreparationFault::InsertRange {
                    field: "pitch scaling",
                },
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    let mut overflow_unison_detune = default_settings();
    overflow_unison_detune.unison_voices = OscillatorUnisonCount::new(3).unwrap();
    overflow_unison_detune.unison_detune = PitchCents::new(1_000_000.0).unwrap();
    let err = compile_with(overflow_unison_detune).unwrap_err();
    assert!(
        matches!(
            err,
            CompileError::NodeNotPreparable {
                fault: PreparationFault::InsertRange {
                    field: "unison_detune",
                },
                ..
            }
        ),
        "unexpected error: {err:?}"
    );

    assert!(OscillatorUnisonCount::try_from(0_u32).is_err());
    assert!(OscillatorUnisonCount::try_from(8_u32).is_err());
    assert_eq!(OscillatorUnisonCount::try_from(7_u32).unwrap().as_u8(), 7);

    // Non-finite summed FM / PM / PWM inputs in Linear FM mode must not latch NaN into Phase.
    let rate = SampleRate::new(44_100.0).unwrap();
    let mut lin_s = default_settings();
    lin_s.fm_mode = OscillatorFmMode::Linear;
    lin_s.fm_amount = BipolarValue::ZERO;
    let p_lin =
        PreparedOscillator::new(lin_s, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st = OscillatorState::initial(lin_s);
    st.trigger(lin_s);
    let bad = st.frame(
        &p_lin,
        OscillatorFrameInputs {
            fm: f32::INFINITY,
            pm: f32::INFINITY,
            pwm: f32::NAN,
            pwm_connected: true,
            ..OscillatorFrameInputs::default()
        },
    );
    assert!(bad.iter().all(|v| v.is_finite()), "bad frame: {bad:?}");
    let after = st.frame(&p_lin, OscillatorFrameInputs::default());
    assert!(
        after.iter().all(|v| v.is_finite()),
        "phase must stay finite after non-finite FM/PM: {after:?}"
    );

    // Finite-but-huge Linear FM must clamp cleanly on both positive and negative overflow
    // without latching NaN into Phase.
    let mut lin_full = default_settings();
    lin_full.fm_mode = OscillatorFmMode::Linear;
    lin_full.fm_amount = BipolarValue::new(1.0).unwrap();
    let p_lin_full =
        PreparedOscillator::new(lin_full, rate, crate::voice::PreparedPitchGlide::SNAP).unwrap();
    let mut st_ovf = OscillatorState::initial(lin_full);
    st_ovf.trigger(lin_full);
    for huge_fm in [1.0e37_f32, -1.0e37_f32] {
        let f = st_ovf.frame(
            &p_lin_full,
            OscillatorFrameInputs {
                fm: huge_fm,
                ..OscillatorFrameInputs::default()
            },
        );
        assert!(f.iter().all(|v| v.is_finite()), "overflow frame: {f:?}");
    }
    let after_ovf = st_ovf.frame(&p_lin_full, OscillatorFrameInputs::default());
    assert!(
        after_ovf.iter().all(|v| v.is_finite()),
        "phase must stay finite after Linear FM overflow: {after_ovf:?}"
    );
}

#[test]
fn compiled_oscillator_routes_all_four_outputs_and_control_audio_mod_ports() {
    let master = NodeId::new(1);
    let slave = NodeId::new(2);
    let out = NodeId::new(3);
    let mut slave_settings = default_settings();
    slave_settings.waveform = OscillatorWaveform::Sawtooth;
    slave_settings.frequency = Hertz::new(660.0).unwrap();
    slave_settings.unison_voices = OscillatorUnisonCount::new(3).unwrap();
    slave_settings.unison_detune = PitchCents::new(25.0).unwrap();
    slave_settings.unison_spread = NormalizedValue::new(1.0).unwrap();

    // 1. Verify all 4 output ports (0=out, 1=out_l, 2=out_r, 3=phase) render distinct
    // expected signals, and hard sync (master.phase -> slave.sync) changes rendered audio.
    let render_port = |output_port: PortId, synced: bool| {
        let mut b = GraphIr::builder()
            .node(
                master,
                IrNodeKind::Oscillator {
                    settings: default_settings(),
                },
                ExecutionScope::Global,
            )
            .node(
                slave,
                IrNodeKind::Oscillator {
                    settings: slave_settings,
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (slave, output_port),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            );
        if synced {
            b = b.connect(
                (master, PortId::new(3)),
                (slave, PortId::new(4)),
                SignalDomain::Audio,
            );
        }
        render_graph(&b.build().unwrap(), 256)
    };

    let out_mono = render_port(PortId::new(0), false);
    let out_l = render_port(PortId::new(1), false);
    let out_r = render_port(PortId::new(2), false);
    let out_l_synced = render_port(PortId::new(1), true);
    let phase_out = render_port(PortId::new(3), false);

    assert_ne!(
        out_l, out_r,
        "out_l and out_r must differ under unison spread"
    );
    assert_ne!(
        out_mono, out_l,
        "mono sum must differ from hard-panned left"
    );
    assert_ne!(
        out_l, out_l_synced,
        "phase->sync cable must change rendered audio"
    );
    assert!(
        phase_out.iter().all(|&s| (0.0..=1.0).contains(&s)) && phase_out.iter().any(|&s| s > 0.5),
        "phase outlet must emit a 0..1 ramp"
    );

    // 2. Exercise audio-domain modulation input ports 5 (fm_audio), 6 (pm_audio),
    // 7 (pwm_audio), and 8 (cross_mod_audio) against their unpatched baselines.
    let mut carrier_settings = default_settings();
    carrier_settings.waveform = OscillatorWaveform::Pulse;
    carrier_settings.cross_mod_amount = NormalizedValue::new(0.8).unwrap();

    let render_audio_mod = |target_port: Option<PortId>| {
        let mut b = GraphIr::builder()
            .node(
                master,
                IrNodeKind::Oscillator {
                    settings: default_settings(),
                },
                ExecutionScope::Global,
            )
            .node(
                slave,
                IrNodeKind::Oscillator {
                    settings: carrier_settings,
                },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (slave, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            );
        if let Some(port) = target_port {
            b = b.connect((master, PortId::FIRST), (slave, port), SignalDomain::Audio);
        }
        render_graph(&b.build().unwrap(), 256)
    };

    let dry = render_audio_mod(None);
    for (name, port) in [
        ("fm_audio", PortId::new(5)),
        ("pm_audio", PortId::new(6)),
        ("pwm_audio", PortId::new(7)),
        ("cross_mod_audio", PortId::new(8)),
    ] {
        let wet = render_audio_mod(Some(port));
        assert!(wet.iter().all(|s| s.is_finite()), "{name} non-finite");
        assert_ne!(dry, wet, "audio modulation port {name} must change output");
    }
}

#[test]
fn static_block_and_phase_fast_paths_are_bit_identical_to_scalar_reference() {
    use crate::dsp::Phase;

    // 1. Phase::new and Phase::advance match rem_euclid(1.0) bit-for-bit across boundary values.
    let probe_values: [f32; 16] = [
        0.0,
        -0.0,
        f32::MIN_POSITIVE,
        1.0e-7,
        0.25,
        0.5,
        f32::from_bits(1.0_f32.to_bits() - 1),
        1.0,
        f32::from_bits(1.0_f32.to_bits() + 1),
        1.5,
        f32::from_bits(2.0_f32.to_bits() - 1),
        2.0,
        3.75,
        -1.0e-7,
        -0.25,
        -2.5,
    ];
    for &x in &probe_values {
        assert_eq!(
            Phase::new(x).as_f32().to_bits(),
            x.rem_euclid(1.0).to_bits(),
            "Phase::new({x:?}) drifted from rem_euclid(1.0)"
        );
    }
    for &base in &[
        0.0_f32,
        -1.0e-8_f32,
        0.25,
        0.75,
        f32::from_bits(1.0_f32.to_bits() - 1),
    ] {
        let p = Phase::new(base);
        for &inc in &[0.0_f32, -0.0, 0.009166667, 0.499, 0.5, -0.125, 1.25] {
            let expected = (p.as_f32() + inc).rem_euclid(1.0);
            assert_eq!(
                p.advance(inc).as_f32().to_bits(),
                expected.to_bits(),
                "Phase({base}).advance({inc}) drifted"
            );
        }
    }

    // 2. apply_fm_hz zero-CV fast path matches general formula bit-for-bit.
    for hz in [0.005_f32, 0.01, 55.0, 440.0, 12_345.6, 150_000.0] {
        let expected = (hz * (0.0_f32 * 2.0).exp2()).clamp(0.01, 100_000.0);
        assert_eq!(
            crate::dsp_math::apply_fm_hz(hz, 0.0).to_bits(),
            expected.to_bits()
        );
        assert_eq!(
            crate::dsp_math::apply_fm_hz(hz, -0.0).to_bits(),
            expected.to_bits()
        );
    }

    // 3. OscillatorState::render_static_block matches per-sample frame() bit-for-bit.
    let rate = SampleRate::new(48_000.0).unwrap();
    let levels = [0.73_f32; 64];
    for waveform in OscillatorWaveform::ALL {
        for anti_alias in [
            OscillatorAntiAlias::Raw,
            OscillatorAntiAlias::PolyBlep,
            OscillatorAntiAlias::MinBlep,
        ] {
            for unison in [1_u8, 5_u8] {
                for phase_offset in [0.0_f32, 0.37_f32] {
                    let mut settings = default_settings();
                    settings.waveform = waveform;
                    settings.anti_alias = anti_alias;
                    settings.unison_voices = OscillatorUnisonCount::new(unison).unwrap();
                    settings.unison_detune = PitchCents::new(19.0).unwrap();
                    settings.unison_spread = NormalizedValue::new(0.8).unwrap();
                    settings.phase = NormalizedValue::new(phase_offset).unwrap();
                    let prepared = PreparedOscillator::new(
                        settings,
                        rate,
                        crate::voice::PreparedPitchGlide::SNAP,
                    )
                    .unwrap();
                    let mut ref_state = OscillatorState::initial(settings);
                    let mut blk_state = OscillatorState::initial(settings);
                    ref_state.trigger(settings);
                    blk_state.trigger(settings);

                    let mut ref_m = [0.0_f32; 64];
                    let mut ref_l = [0.0_f32; 64];
                    let mut ref_r = [0.0_f32; 64];
                    let mut ref_p = [0.0_f32; 64];
                    for i in 0..64 {
                        let [m, l, r, p] = ref_state.frame(
                            &prepared,
                            OscillatorFrameInputs {
                                level: Some(levels[i]),
                                ..OscillatorFrameInputs::default()
                            },
                        );
                        ref_m[i] = m;
                        ref_l[i] = l;
                        ref_r[i] = r;
                        ref_p[i] = p;
                    }

                    let mut blk_m = [0.0_f32; 64];
                    let mut blk_l = [0.0_f32; 64];
                    let mut blk_r = [0.0_f32; 64];
                    let mut blk_p = [0.0_f32; 64];
                    blk_state.render_static_block(
                        &prepared,
                        &prepared.unison_detune_ratios,
                        &levels,
                        crate::voice::oscillator::OscillatorBlockOutputs {
                            mono: &mut blk_m,
                            left: Some(&mut blk_l),
                            right: Some(&mut blk_r),
                            phase: Some(&mut blk_p),
                        },
                    );

                    for i in 0..64 {
                        assert_eq!(
                            blk_m[i].to_bits(),
                            ref_m[i].to_bits(),
                            "{waveform:?}/{anti_alias:?}/u{unison}/p{phase_offset} mono[{i}]"
                        );
                        assert_eq!(
                            blk_l[i].to_bits(),
                            ref_l[i].to_bits(),
                            "{waveform:?}/{anti_alias:?}/u{unison}/p{phase_offset} left[{i}]"
                        );
                        assert_eq!(
                            blk_r[i].to_bits(),
                            ref_r[i].to_bits(),
                            "{waveform:?}/{anti_alias:?}/u{unison}/p{phase_offset} right[{i}]"
                        );
                        assert_eq!(
                            blk_p[i].to_bits(),
                            ref_p[i].to_bits(),
                            "{waveform:?}/{anti_alias:?}/u{unison}/p{phase_offset} phase[{i}]"
                        );
                    }
                    assert_eq!(blk_state, ref_state);
                }
            }
        }
    }
}
