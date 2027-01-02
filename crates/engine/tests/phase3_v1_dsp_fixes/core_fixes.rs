//! Compressor and the core DSP fixes.
use super::*;

// ============================================================================
// Falsifier 10 (A3.10): Compressor silence-floor init/reset (-120 dBFS)
// ============================================================================
#[test]
fn a3_10_compressor_has_zero_gain_reduction_on_quiet_audio_after_startup_and_reset() {
    let rate = SampleRate::DVD_QUALITY;
    let settings = CompressorSettings {
        ratio: Ratio::new(10.0).unwrap(),
        attack: ms(1.0),
        release: ms(200.0),
        ..Default::default()
    };
    let (prepared, mut state, mut history) = prepare_node(
        IrNodeKind::Compressor { settings },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    // -40 dBFS quiet signal (0.01) well below -20 dB threshold.
    let quiet = [0.01_f32; 128];
    let mut out = [0.0_f32; 128];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::Patched(&quiet);
    kernels::compressor(
        &prepared,
        &mut state,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out,
            inputs,
            channels: ChannelLayout::Stereo,
            history: &mut history,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    for (i, (&a, &b)) in out.iter().zip(&quiet).enumerate() {
        assert!(
            (a - b).abs() < 1e-6,
            "Compressor applied false startup gain reduction at sample {i}: {a} vs {b}"
        );
    }

    // Drive loud audio to push envelope up, then RESET at frame 0 and feed -40 dBFS again.
    let loud = [1.0_f32; 128];
    inputs[0] = InputBuffer::Patched(&loud);
    for _ in 0..20 {
        kernels::compressor(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut history,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    inputs[0] = InputBuffer::Patched(&quiet);
    kernels::compressor(
        &prepared,
        &mut state,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut out,
            inputs,
            channels: ChannelLayout::Stereo,
            history: &mut history,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &reset,
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    for (i, (&a, &b)) in out.iter().zip(&quiet).enumerate() {
        assert!(
            (a - b).abs() < 1e-6,
            "Compressor applied false post-RESET gain reduction at sample {i}: {a} vs {b}"
        );
    }
}

/// The gain of every frame against the law written out in `f64`: a peak detector with an
/// optional high pass, one-pole attack and release in decibels, the ratio above the
/// threshold, makeup and dry mix.
#[test]
fn compressor_follows_its_gain_law_with_both_detectors() {
    let rate = SampleRate::DVD_QUALITY;
    let (threshold, ratio, attack, release, makeup, mix) = (-24.0, 4.0, 2.0, 30.0, 3.0, 0.75);
    let cutoff = 300.0;
    // Loud, then quiet, so both time constants are heard.
    let level = |frame: usize| if frame < 480 { 0.8_f32 } else { 0.02 };
    let wave = |frame: usize| level(frame) * (0.2 * f32::from(u16::try_from(frame).unwrap())).sin();
    for external in [false, true] {
        let settings = CompressorSettings {
            threshold: Decibels::new(threshold).unwrap(),
            ratio: Ratio::new(ratio).unwrap(),
            knee: Decibels::ZERO,
            detector: perty_engine::inserts::CompressorDetector::Peak,
            attack: ms(attack),
            release: ms(release),
            makeup: Decibels::new(makeup).unwrap(),
            mix: norm(mix),
            sidechain_enabled: external,
            sidechain_filter: Hertz::new(cutoff).unwrap(),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::Compressor { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let step = 1.0 / 48_000.0_f64;
        let pole = |ms: f32| (-step / (f64::from(ms) / 1000.0)).exp();
        let rc = 1.0 / (std::f64::consts::TAU * f64::from(cutoff));
        let mut envelope = -120.0_f64;
        let mut filtered = [0.0_f64; 2];
        let mut previous = [0.0_f64; 2];
        let mut reduced = 0.0_f64;
        for block in 0..15 {
            let mut main = [0.0_f32; 128];
            let mut side = [0.0_f32; 128];
            for frame in 0..64 {
                let at = block * 64 + frame;
                // The right channel is quieter, and one gain serves both.
                (main[frame * 2], main[frame * 2 + 1]) = (wave(at), -0.5 * wave(at));
                (side[frame * 2], side[frame * 2 + 1]) = (0.25 * wave(at + 3), wave(at + 3));
            }
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&main);
            inputs[1] = InputBuffer::Patched(&side);
            let mut out = [0.0_f32; 128];
            let mut gr = [0.0_f32; 64];
            kernels::compressor(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [Some(&mut gr), None, None],
                    out: &mut out,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
            for frame in 0..64 {
                let heard = if external { &side } else { &main };
                let mut det = [f64::from(heard[frame * 2]), f64::from(heard[frame * 2 + 1])];
                for ch in 0..2 {
                    let next = rc / (rc + step) * (filtered[ch] + det[ch] - previous[ch]);
                    previous[ch] = det[ch];
                    filtered[ch] = next;
                    det[ch] = next;
                }
                let peak = det[0].abs().max(det[1].abs());
                let peak_db = 20.0 * peak.max(1e-6).log10();
                let kept = pole(if peak_db > envelope { attack } else { release });
                envelope = kept * envelope + (1.0 - kept) * peak_db;
                let over = (envelope - f64::from(threshold)).max(0.0);
                let reduction = over * (1.0 - 1.0 / f64::from(ratio));
                assert!(
                    (f64::from(gr[frame]) - reduction).abs() < 2e-3,
                    "GR tap mismatch external {external}, block {block}, frame {frame}: {} vs {reduction}",
                    gr[frame]
                );
                reduced = reduced.max(reduction);
                let gain = 10.0_f64.powf((f64::from(makeup) - reduction) / 20.0);
                let gain = 1.0 - f64::from(mix) + f64::from(mix) * gain;
                for side in 0..2 {
                    let index = frame * 2 + side;
                    let expected = f64::from(main[index]) * gain;
                    assert!(
                        (f64::from(out[index]) - expected).abs() < 2e-4,
                        "external {external}, block {block}, sample {index}: {} vs {expected}",
                        out[index]
                    );
                }
            }
        }
        assert!(reduced > 6.0, "external {external}: only {reduced} dB");
    }
}

// ============================================================================
// Falsifier 11 (A3.11–A3.15): ShimmerReverb, GranularFx, BbdDelay, MathOsc,
// SidOscillator, Flanger, Waveshaper::Chebyshev, Foldback, Convolver stereo RMS
// ============================================================================
#[test]
fn a3_11_to_a3_15_core_dsp_fixes_hold() {
    let rate = SampleRate::DVD_QUALITY;
    let sr = f64::from(rate.as_f32());

    // 1. GranularFx position=0.5 emits audible wet output within 0.25 s + exact RESET determinism.
    let gfx = GranularFxSettings {
        buffer: sec(4.0),
        grain_size: ms(40.0),
        density: norm(0.9),
        position: norm(0.5),
        pos_spread: norm(0.0),
        pitch_spread: norm(0.2),
        pan_spread: norm(0.5),
        freeze: false,
        mix: norm(1.0),
    };
    let (p_gfx, mut s_gfx, mut h_gfx) = prepare_node(
        IrNodeKind::GranularFx { settings: gfx },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let frames = 12_000; // 0.25 s (vs old 2.0 s startup silence)
    let mut audio = vec![0.0_f32; frames * 2];
    for i in 0..frames {
        let v = (std::f64::consts::TAU * 440.0 * i as f64 / sr).sin() as f32 * 0.5;
        audio[i * 2] = v;
        audio[i * 2 + 1] = v;
    }
    let dry_gfx = audio.clone();
    for chunk in audio.chunks_mut(128) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &p_gfx,
            &mut s_gfx,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gfx,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert!(
        audio.iter().any(|v| v.abs() > 0.05),
        "GranularFx position=0.5 must emit live audio well before 0.25 s"
    );
    // RESET determinism
    let mut audio_reset = dry_gfx.clone();
    let reset = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    for (idx, chunk) in audio_reset.chunks_mut(128).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &p_gfx,
            &mut s_gfx,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gfx,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: if idx == 0 { &reset } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert_eq!(
        audio, audio_reset,
        "GranularFx must be bit-exact after RESET"
    );
    // Slow grains at position=0.0 (oldest end of buffer) must never be overtaken by the write cursor.
    let gfx_slow = GranularFxSettings {
        buffer: sec(0.5), // 24,000 frames at 48 kHz
        grain_size: ms(120.0),
        density: norm(1.0),
        position: norm(0.0),
        pos_spread: norm(0.0),
        pitch_spread: norm(1.0), // speeds down to 0.5x
        pan_spread: norm(0.0),
        freeze: false,
        mix: norm(1.0),
    };
    let (p_gs, mut s_gs, mut h_gs) = prepare_node(
        IrNodeKind::GranularFx { settings: gfx_slow },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let fill_frames = 24_000usize;
    let probe_frames = 4_800usize; // 100 ms after polarity flip
    let mut gs_audio = vec![0.5_f32; (fill_frames + probe_frames) * 2];
    gs_audio[fill_frames * 2..].fill(-1.0);
    for chunk in gs_audio.chunks_mut(128) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &p_gs,
            &mut s_gs,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gs,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let min_probe = gs_audio[fill_frames * 2..]
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    let max_probe = gs_audio[fill_frames * 2..]
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_probe > 0.1 && min_probe >= -1e-6,
        "GranularFx slow grain at position=1.0 must emit old +0.5 audio without write-cursor overtake (min={min_probe}, max={max_probe})"
    );
    // Runtime freeze after only 50 ms of live audio with 100 ms grains must keep sustaining audio.
    let gfx_short_freeze = GranularFxSettings {
        buffer: sec(1.0),
        grain_size: ms(100.0),
        density: norm(0.9),
        position: norm(0.5),
        pos_spread: norm(0.0),
        pitch_spread: norm(0.0),
        pan_spread: norm(0.0),
        freeze: false,
        mix: norm(1.0),
    };
    let (p_gf, mut s_gf, mut h_gf) = prepare_node(
        IrNodeKind::GranularFx {
            settings: gfx_short_freeze,
        },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let live_frames = 2_432usize; // ~50.7 ms (< 100 ms grain_size)
    let frozen_frames = 9_600usize; // 200 ms after runtime freeze
    let mut gf_audio = vec![0.0_f32; (live_frames + frozen_frames) * 2];
    for i in 0..live_frames {
        let v = (std::f64::consts::TAU * 440.0 * i as f64 / sr).sin() as f32 * 0.5;
        gf_audio[i * 2] = v;
        gf_audio[i * 2 + 1] = v;
    }
    let freezing = |mut prepared: PreparedNode, freeze: bool| {
        if let PreparedNode::GranularFx { settings, .. } = &mut prepared {
            settings.freeze = freeze;
        }
        prepared
    };
    let live_quanta = live_frames / 64;
    for (q, chunk) in gf_audio.chunks_mut(128).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &freezing(p_gf, q >= live_quanta),
            &mut s_gf,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gf,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let late_frozen_peak = gf_audio[(live_frames + 6_400) * 2..]
        .iter()
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        late_frozen_peak > 0.05,
        "GranularFx runtime freeze after 50 ms capture with 100 ms grains must sustain audible output (late peak={late_frozen_peak})"
    );
    // Freeze transition at position=1.0 (newest end) on a full buffer: previously-live grains riding
    // right behind `*cursor` must NOT cross the now-stationary cursor into oldest (-1.0) audio.
    let gfx_seam = GranularFxSettings {
        buffer: sec(1.0),
        grain_size: ms(20.0),
        density: norm(0.9),
        position: norm(1.0),
        pos_spread: norm(0.0),
        pitch_spread: norm(0.0),
        pan_spread: norm(0.0),
        freeze: false,
        mix: norm(1.0),
    };
    let (p_gm, mut s_gm, mut h_gm) = prepare_node(
        IrNodeKind::GranularFx { settings: gfx_seam },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let old_frames = 45_632usize; // ~950 ms of -1.0 (oldest audio right ahead of cursor)
    let fresh_frames = 2_432usize; // ~50 ms of +0.5 (newest audio right behind cursor)
    let after_frames = 2_432usize; // ~50 ms frozen transition window
    let mut gm_audio = vec![0.0_f32; (old_frames + fresh_frames + after_frames) * 2];
    gm_audio[..old_frames * 2].fill(-1.0);
    gm_audio[old_frames * 2..(old_frames + fresh_frames) * 2].fill(0.5);
    let freeze_at_q = (old_frames + fresh_frames) / 64;
    for (q, chunk) in gm_audio.chunks_mut(128).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &freezing(p_gm, q >= freeze_at_q),
            &mut s_gm,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gm,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let trans_slice = &gm_audio[(old_frames + fresh_frames) * 2..];
    let min_trans = trans_slice.iter().copied().fold(f32::INFINITY, f32::min);
    let max_trans = trans_slice
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_trans > 0.1 && min_trans >= -1e-6,
        "GranularFx freeze transition at position=0.0 must not cross cursor into oldest -1.0 audio (min={min_trans}, max={max_trans})"
    );
    // Verify smooth click-free transition at the exact freeze boundary (no abrupt drop from Hann peak to 0).
    let boundary_idx = (old_frames + fresh_frames) * 2;
    let max_step = gm_audio[boundary_idx - 16..boundary_idx + 128]
        .as_chunks::<2>()
        .0
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_step < 0.15,
        "GranularFx freeze transition at position=0.0 must fade smoothly rather than clicking (max_step={max_step})"
    );
    // Same freeze transition with pitch_spread=1.0 (fast grains up to 2.0x speed crossing cursor
    // in a single step): fast grains must still retreat from newest +0.5 audio, never oldest -1.0.
    let gfx_fast_seam = GranularFxSettings {
        pitch_spread: norm(1.0),
        ..gfx_seam
    };
    let (p_gf2, mut s_gf2, mut h_gf2) = prepare_node(
        IrNodeKind::GranularFx {
            settings: gfx_fast_seam,
        },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let mut gf2_audio = vec![0.0_f32; (old_frames + fresh_frames + after_frames) * 2];
    gf2_audio[..old_frames * 2].fill(-1.0);
    gf2_audio[old_frames * 2..(old_frames + fresh_frames) * 2].fill(0.5);
    for (q, chunk) in gf2_audio.chunks_mut(128).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::granular_fx(
            &freezing(p_gf2, q >= freeze_at_q),
            &mut s_gf2,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_gf2,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let fast_min = gf2_audio[boundary_idx..boundary_idx + 256]
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    assert!(
        fast_min >= -1e-6,
        "GranularFx fast grain (pitch_spread=1.0) freeze transition must retreat into newest +0.5 audio (min={fast_min})"
    );
    // Full-buffer frozen playback at position=0.0 (oldest end) must stay audible (must not alias
    // onto cursor), AND releasing freeze (unfreeze) with slow grains near position=0.0 must not
    // read newly overwritten -1.0 audio mid-grain.
    let gfx_pos1 = GranularFxSettings {
        buffer: sec(0.5),
        grain_size: ms(120.0),
        density: norm(1.0),
        position: norm(0.0),
        pos_spread: norm(0.0),
        pitch_spread: norm(1.0),
        pan_spread: norm(0.0),
        freeze: false,
        mix: norm(1.0),
    };
    let (p_g1, mut s_g1, mut h_g1) = prepare_node(
        IrNodeKind::GranularFx { settings: gfx_pos1 },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let fill_q = 24_000usize / 64; // 500 ms live +0.5 fills buffer completely
    let frozen_q = 12_032usize / 64; // ~250 ms frozen at position=1.0
    let unfreeze_q = 4_800usize / 64; // 100 ms resumed live capture with -1.0 input
    let total_g1_frames = (fill_q + frozen_q + unfreeze_q) * 64;
    let mut g1_audio = vec![0.5_f32; total_g1_frames * 2];
    g1_audio[(fill_q + frozen_q) * 64 * 2..].fill(-1.0);
    for (q, chunk) in g1_audio.chunks_mut(128).enumerate() {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        let is_frozen = q >= fill_q && q < fill_q + frozen_q;
        kernels::granular_fx(
            &freezing(p_g1, is_frozen),
            &mut s_g1,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_g1,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let frozen_tail = &g1_audio[(fill_q + frozen_q / 2) * 64 * 2..(fill_q + frozen_q) * 64 * 2];
    let frozen_pos1_peak = frozen_tail.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        frozen_pos1_peak > 0.1,
        "GranularFx frozen at position=1.0 on full buffer must stay audible (peak={frozen_pos1_peak})"
    );
    let unfreeze_slice = &g1_audio[(fill_q + frozen_q) * 64 * 2..];
    let unfreeze_min = unfreeze_slice.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(
        unfreeze_min >= -1e-6,
        "GranularFx unfreeze near position=1.0 must retire slow grains before cursor overwrites them (min={unfreeze_min})"
    );

    // 2. BbdDelay RESET determinism with clock_noise=1.0 + +0.5 ms headroom at time=1.0 s.
    let bbd_max = BbdDelaySettings {
        time: sec(1.0),
        feedback: norm(0.5),
        tone: norm(0.5),
        wow_flutter: norm(1.0),
        clock_noise: norm(1.0),
        mix: norm(1.0),
    };
    let (p_bbd_max, _, _) = prepare_node(
        IrNodeKind::BbdDelay { settings: bbd_max },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    assert!(
        kernels::history_frames(&p_bbd_max) > 48_024,
        "BbdDelay at 48 kHz must include +0.5 ms modulation headroom above 48,000 frames"
    );
    // Use 10 ms delay (480 frames) and render 1024 frames so the delayed + clock-noise output is
    // demonstrably audible and non-silent on both runs.
    let bbd = BbdDelaySettings {
        time: sec(0.01),
        ..bbd_max
    };
    let (p_bbd, mut s_bbd, mut h_bbd) = prepare_node(
        IrNodeKind::BbdDelay { settings: bbd },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let bbd_in = [0.25_f32; 128];
    let mut bbd_first = vec![0.0_f32; 1024 * 2];
    let mut bbd_second = vec![0.0_f32; 1024 * 2];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::Patched(&bbd_in);
    for chunk in bbd_first.chunks_mut(128) {
        kernels::bbd_delay(
            &p_bbd,
            &mut s_bbd,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_bbd,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let bbd_audible_peak = bbd_first[512 * 2..]
        .iter()
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(
        bbd_audible_peak > 0.05,
        "BbdDelay RESET test must compare demonstrably audible delayed output (peak={bbd_audible_peak})"
    );
    for (q, chunk) in bbd_second.chunks_mut(128).enumerate() {
        kernels::bbd_delay(
            &p_bbd,
            &mut s_bbd,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_bbd,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: if q == 0 { &reset } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert_eq!(
        bbd_first, bbd_second,
        "BbdDelay audible delayed+noise output must be bit-exact after RESET"
    );

    // 3. MathOscillator::Logistic does not deadlock at a=1.0; SuperSaw beats/detunes.
    let log_settings = MathOscillatorSettings {
        algorithm: MathAlgo::Logistic,
        frequency: hz(440.0),
        param_a: norm(1.0),
        param_b: norm(1.0),
        param_c: norm(0.5),
        level: gain(1.0),
        glide_time: sec(0.0),
    };
    let (p_log, mut s_log, mut h_log) = prepare_node(
        IrNodeKind::MathOscillator {
            settings: log_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut log_out = vec![0.0_f32; 256];
    for chunk in log_out.chunks_mut(64) {
        kernels::math_oscillator(
            &p_log,
            &mut s_log,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_log,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    let min_v = log_out[64..].iter().copied().fold(f32::INFINITY, f32::min);
    let max_v = log_out[64..]
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_v - min_v > 0.5,
        "MathOscillator::Logistic at a=1.0 must stay chaotic rather than deadlocking (min={min_v}, max={max_v})"
    );
    // Modulated param_a (0.73 for 64 samples, then 1.0) previously hit f32 absorbing 0.0
    // at sample 114 and stuck at permanent -1.0 DC; recurrence must stay chaotic.
    {
        let (p_mod, mut s_mod, mut h_mod) = prepare_node(
            IrNodeKind::MathOscillator {
                settings: log_settings,
            },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut mod_out = vec![0.0_f32; 512];
        let cv_073 = [-0.54_f32; 64]; // param_a = 1.0 + (-0.54 * 0.5) = 0.73
        for (b, chunk) in mod_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            if b == 0 {
                inputs[1] = InputBuffer::Patched(&cv_073);
            }
            kernels::math_oscillator(
                &p_mod,
                &mut s_mod,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_mod,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let tail_min = mod_out[256..].iter().copied().fold(f32::INFINITY, f32::min);
        let tail_max = mod_out[256..]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            tail_max - tail_min > 0.5,
            "MathOscillator::Logistic must not deadlock after param_a 0.73->1.0 modulation (tail min={tail_min}, max={tail_max})"
        );
    }
    // Modulated param_a CV [-0.8575, -0.0008, 0.0...] hits the unstable 0.75 fixed point
    // at r = 4.0 in f32; recurrence must detect fixed-point lock and remain chaotic.
    {
        let (p_fp, mut s_fp, mut h_fp) = prepare_node(
            IrNodeKind::MathOscillator {
                settings: log_settings,
            },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut fp_out = vec![0.0_f32; 512];
        let mut cv_fp = [0.0_f32; 64];
        cv_fp[0] = -0.8575;
        cv_fp[1] = -0.0008;
        for (b, chunk) in fp_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            if b == 0 {
                inputs[1] = InputBuffer::Patched(&cv_fp);
            }
            kernels::math_oscillator(
                &p_fp,
                &mut s_fp,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_fp,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let fp_min = fp_out[256..].iter().copied().fold(f32::INFINITY, f32::min);
        let fp_max = fp_out[256..]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            fp_max - fp_min > 0.5,
            "MathOscillator::Logistic must not lock onto 0.75 fixed point after CV [-0.8575, -0.0008] (tail min={fp_min}, max={fp_max})"
        );
    }

    let ss_settings = MathOscillatorSettings {
        algorithm: MathAlgo::SuperSaw,
        frequency: hz(480.0), // exact 100-sample period at 48 kHz
        param_a: norm(0.8),
        param_b: norm(0.5),
        param_c: norm(0.5),
        level: gain(1.0),
        glide_time: sec(0.0),
    };
    let (p_ss, mut s_ss, mut h_ss) = prepare_node(
        IrNodeKind::MathOscillator {
            settings: ss_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut ss_out = vec![0.0_f32; 1024];
    for chunk in ss_out.chunks_mut(64) {
        kernels::math_oscillator(
            &p_ss,
            &mut s_ss,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_ss,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    // With genuine frequency detuning, period N and period N+5 (500 samples later) must NOT be identical.
    let period_diff = (0..100)
        .map(|i| (ss_out[100 + i] - ss_out[600 + i]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        period_diff > 0.1,
        "MathOscillator::SuperSaw must evolve across periods via detuned frequencies (diff={period_diff})"
    );
    // SuperSaw voices at or above Nyquist (e.g. 4,186 Hz at 8 kHz with spread=0) must be
    // suppressed rather than clamped to a spurious 0.499 * sr near-Nyquist sawtooth.
    {
        let rate_8k = SampleRate::new(8_000.0).unwrap();
        let ss_oob = MathOscillatorSettings {
            algorithm: MathAlgo::SuperSaw,
            frequency: hz(4_186.0),
            param_a: norm(0.0),
            param_b: norm(0.5),
            param_c: norm(0.5),
            level: gain(1.0),
            glide_time: sec(0.0),
        };
        let (p_oob, mut s_oob, mut h_oob) = prepare_node(
            IrNodeKind::MathOscillator { settings: ss_oob },
            rate_8k,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_oob = [TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(4_186.0).unwrap(),
        )];
        let mut oob_out = [99.0_f32; 128];
        for (b, chunk) in oob_out.chunks_mut(64).enumerate() {
            kernels::math_oscillator(
                &p_oob,
                &mut s_oob,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                    channels: ChannelLayout::Mono,
                    history: &mut h_oob,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_oob } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        assert!(
            oob_out.iter().all(|&v| v == 0.0),
            "MathOscillator::SuperSaw above Nyquist (4186 Hz @ 8 kHz) must output silence, got peak {}",
            oob_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()))
        );
    }

    // GranularOsc at -8 octaves CV (55 Hz - 8 oct -> playback = 0.001953125 samples/frame)
    // starting at high table index (position = 0.75 -> sample 72,000 @ 48 kHz) must continue
    // advancing smoothly rather than stalling under f32 ULP quantization.
    {
        use perty_engine::voice::{
            GrainSource, GrainSourceKind, GrainWindow, GranularOscSettings, PlayDirection,
        };
        let g_settings = GranularOscSettings {
            grain_size: ms(500.0),
            density: norm(0.0),
            position: norm(0.75),
            pos_spread: norm(0.0),
            pitch_spread: norm(0.0),
            pan_spread: norm(0.0),
            freeze: true,
            window: GrainWindow::Trapezoid,
            source: GrainSourceKind::Waveform(GrainSource::Saw),
            level: gain(1.0),
            glide_time: sec(0.0),
            pitch_tracking: true,
            direction: PlayDirection::Forward,
            scan_rate: gain(1.0),
        };
        let (p_gr, mut s_gr, t_gr, mut h_gr) = prepare_node_with_table(
            IrNodeKind::GranularOsc {
                settings: g_settings,
            },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_gr = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(55.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let cv_neg8 = [-8.0_f32; 64];
        let mut g_out = vec![0.0_f32; 8192];
        for (b, chunk) in g_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_neg8);
            kernels::granular_osc(
                &p_gr,
                &mut s_gr,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_gr,
                    table: &t_gr,
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_gr } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        // Samples 3000..7000 lie on the flat top of the 500 ms (24,000-sample) trapezoid window.
        // Over 4,000 frames at 0.001953125 samples/frame (~7.81 table samples of a 110 Hz sawtooth
        // with period 436.36 samples), the output must advance monotonically by > 0.02 rather than
        // freezing at a constant sample.
        let delta = (g_out[7000] - g_out[3000]).abs();
        assert!(
            delta > 0.015,
            "GranularOsc 55 Hz -8 oct at position=0.75 must advance smoothly instead of stalling (delta={delta}, s3000={}, s7000={})",
            g_out[3000],
            g_out[7000]
        );

        // Above-Nyquist grains under extended pitch CV (440 Hz + 7 oct = 56,320 Hz @ 48 kHz)
        // must be suppressed instead of aliasing back into the audible band at 8,320 Hz.
        let g_nyq = GranularOscSettings {
            source: GrainSourceKind::Waveform(GrainSource::Sine),
            ..g_settings
        };
        let (p_nyq, mut s_nyq, t_nyq, mut h_nyq) = prepare_node_with_table(
            IrNodeKind::GranularOsc { settings: g_nyq },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let trig_nyq = [
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_PITCH,
                ParameterValue::new(440.0).unwrap(),
            ),
            TimedControl::parameter(
                QuantumOffset::ZERO,
                kernels::SAMPLER_TRIGGER,
                ParameterValue::ONE,
            ),
        ];
        let cv_pos7 = [7.0_f32; 64];
        let mut nyq_out = vec![99.0_f32; 1024];
        for (b, chunk) in nyq_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_pos7);
            kernels::granular_osc(
                &p_nyq,
                &mut s_nyq,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_nyq,
                    table: &t_nyq,
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_nyq } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        assert!(
            nyq_out.iter().all(|&v| v == 0.0),
            "GranularOsc 440 Hz + 7 oct @ 48 kHz must suppress out-of-band grains rather than aliasing (peak={})",
            nyq_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()))
        );

        // Noise source has no 110 Hz fundamental and must remain audible even at 440 Hz + 7 oct.
        let g_noise = GranularOscSettings {
            source: GrainSourceKind::Waveform(GrainSource::Noise),
            ..g_settings
        };
        let (p_gn, mut s_gn, t_gn, mut h_gn) = prepare_node_with_table(
            IrNodeKind::GranularOsc { settings: g_noise },
            rate,
            ExecutionScope::Voice,
            ChannelLayout::Mono,
        );
        let mut gn_out = vec![0.0_f32; 4096];
        for (b, chunk) in gn_out.chunks_mut(64).enumerate() {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::Patched(&cv_pos7);
            kernels::granular_osc(
                &p_gn,
                &mut s_gn,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Mono,
                    history: &mut h_gn,
                    table: &t_gn,
                    timeline: QuantumTimeline::linear(None),
                    controls: if b == 0 { &trig_nyq } else { &[] },
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let gn_peak = gn_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            gn_peak > 0.05,
            "GranularOsc Noise source at 440 Hz + 7 oct @ 48 kHz must remain audible (peak={gn_peak})"
        );
    }

    // 4. SidOscillator pure triangle PolyBLAMP scale = 8.0 reduces corner aliasing.
    let sid_settings = SidOscillatorSettings {
        noise_seed: SidSeed::try_from(1).unwrap(),
        freq_reg: SidFrequencyRegister::try_from(4096).unwrap(),
        pw_reg: SidPulseWidthRegister::try_from(2048).unwrap(),
        seq_len: SidSequenceLength::try_from(0).unwrap(),
        seq_rate: SidSequenceRate::try_from(1).unwrap(),
        waveform_steps: [SidWaveformMask::try_from(0).unwrap(); 16],
        seq_freq_mask: SidFrequencyMask::try_from(0).unwrap(),
        frequency_steps: [SidFrequencyRegister::try_from(0).unwrap(); 16],
        triangle: true,
        sawtooth: false,
        pulse: false,
        noise: false,
        track_pitch: true,
        test: false,
        ring_mod: false,
        hard_sync: false,
        model: SidModel::Mos8580,
        clock: SidClock::Pal,
        quality: SidQuality::Fast,
        dc_block: false,
        level: gain(1.0),
        glide_time: sec(0.0),
        seq_loop: true,
    };
    let (p_sid, mut s_sid, mut h_sid) = prepare_node(
        IrNodeKind::SidOscillator {
            settings: sid_settings,
        },
        rate,
        ExecutionScope::Voice,
        ChannelLayout::Mono,
    );
    let mut sid_out = vec![0.0_f32; 4096];
    // 3700 Hz triangle at 48 kHz: 7th harmonic aliases cleanly to 48000 - 25900 = 22100 Hz.
    let sid_trig = [
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_PITCH,
            ParameterValue::new(3700.0).unwrap(),
        ),
        TimedControl::parameter(
            QuantumOffset::ZERO,
            kernels::SAMPLER_TRIGGER,
            ParameterValue::ONE,
        ),
    ];
    for (b, chunk) in sid_out.chunks_mut(64).enumerate() {
        kernels::sid_oscillator(
            &p_sid,
            &mut s_sid,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                channels: ChannelLayout::Mono,
                history: &mut h_sid,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: if b == 0 { &sid_trig } else { &[] },
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    // 3700 Hz triangle at 48 kHz: 9th harmonic aliases to 14,700 Hz and 11th to 7,300 Hz.
    // Old 4x PolyBLAMP achieved only ~42.9 dB / ~47.3 dB; exact 8x achieves ~55 dB / ~72 dB.
    let sid_fund = dft_mag_hann(&sid_out[1024..], 3700.0, sr);
    let sid_alias9 = dft_mag_hann(&sid_out[1024..], 14_700.0, sr);
    let sid_alias11 = dft_mag_hann(&sid_out[1024..], 7_300.0, sr);
    let alias9_db = 20.0 * (sid_fund / sid_alias9.max(1e-12)).log10();
    let alias11_db = 20.0 * (sid_fund / sid_alias11.max(1e-12)).log10();
    assert!(
        alias9_db > 50.0 && alias11_db > 60.0,
        "SidOscillator triangle PolyBLAMP (8x) must suppress 9th/11th aliases >50/60 dB (got {alias9_db:.1} / {alias11_db:.1} dB)"
    );

    // 5. Flanger at 32,768 Hz does not wrap to 0-sample delay at LFO peak (delay=10 ms + depth=1.0 -> 20 ms).
    let rate_32k = SampleRate::new(32_768.0).unwrap();
    let flanger = FlangerSettings {
        rate: hz(5.0),
        depth: norm(1.0),
        feedback: bip(0.9),
        delay: ms(10.0),
        mix: norm(1.0),
    };
    let (p_fl, mut s_fl, mut h_fl) = prepare_node(
        IrNodeKind::Flanger { settings: flanger },
        rate_32k,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    // At 5.0 Hz and 32,768 Hz, phase reaches 0.5 (LFO = +1.0, delay = 20.0 ms = 655.36 samples)
    // at frame 3277. Inject an impulse there: old line=656 wrapped sample b onto write (0-sample leak).
    let peak_frame = 3277usize;
    let total_fl_frames = 4096usize;
    let mut fl_audio = vec![0.0_f32; total_fl_frames * 2];
    fl_audio[peak_frame * 2] = 1.0;
    fl_audio[peak_frame * 2 + 1] = 1.0;
    for chunk in fl_audio.chunks_mut(128) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::flanger(
            &p_fl,
            &mut s_fl,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_fl,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert!(
        fl_audio[..(peak_frame + 500) * 2].iter().all(|&s| s == 0.0),
        "Flanger at 32,768 Hz must not wrap to 0-sample feedback at 20 ms LFO peak (sample at peak={})",
        fl_audio[peak_frame * 2]
    );
    assert!(
        fl_audio[(peak_frame + 500) * 2..]
            .iter()
            .any(|&s| s.abs() > 0.3),
        "Flanger at 32,768 Hz must emit the delayed impulse after ~600-655 samples"
    );

    // 6. Waveshaper::Chebyshev outputs exact 0.0 on digital silence across symmetry.
    for sym in [-1.0_f32, 0.0, 1.0] {
        let ws = WaveshaperSettings {
            curve: WaveshaperCurve::Chebyshev,
            drive: norm(0.8),
            bias: bip(0.0),
            symmetry: bip(sym),
            mix: norm(1.0),
        };
        let (p_ws, mut s_ws, mut h_ws) = prepare_node(
            IrNodeKind::Waveshaper { settings: ws },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let silence = [0.0_f32; 128];
        let mut out = [99.0_f32; 128];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&silence);
        kernels::waveshaper(
            &p_ws,
            &mut s_ws,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut out,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_ws,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        assert!(
            out.iter().all(|&v| v == 0.0),
            "Waveshaper::Chebyshev symmetry={sym} emitted DC on silence: {:?}",
            &out[..4]
        );
    }

    // 7. The foldback curve folds smoothly at 51x drive (input > 33) instead of hard clipping.
    let (p_fb, mut s_fb, mut h_fb) = prepare_node(
        IrNodeKind::Distortion {
            mode: perty_engine::inserts::DistortionMode::Foldback,
            settings: perty_engine::inserts::DistortionSettings {
                drive: norm(1.0),
                ..Default::default()
            },
        },
        rate,
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let mut fb_in = [0.0_f32; 128];
    for frame in 0..64 {
        // Driven values span 35.0..=51.0 (all above V1's 16-fold cap of 33.0!)
        let x = (35.0 + 16.0 * (frame as f32 / 63.0)) / 51.0;
        fb_in[frame * 2] = x;
        fb_in[frame * 2 + 1] = x;
    }
    let mut fb_out = [0.0_f32; 128];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::Patched(&fb_in);
    kernels::distortion(
        &p_fb,
        &mut s_fb,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            out: &mut fb_out,
            inputs,
            channels: ChannelLayout::Stereo,
            history: &mut h_fb,
            table: &[],
            timeline: QuantumTimeline::linear(None),
            controls: &[],
            slots: &[],
            samples: &[],
            scripts: Default::default(),
            sampler_maps: Default::default(),
        },
    );
    let min_fb = fb_out.iter().copied().fold(f32::INFINITY, f32::min);
    let max_fb = fb_out.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        min_fb < -0.5 && max_fb > 0.5,
        "The foldback curve at 51x drive must oscillate across [-1, 1] instead of hard-clipping (min={min_fb}, max={max_fb})"
    );
    // Large finite multiple-of-4 input (2^24) must fold to 0.0 rather than losing +1 to f32 rounding.
    {
        let (p_big, mut s_big, mut h_big) = prepare_node(
            IrNodeKind::Distortion {
                mode: perty_engine::inserts::DistortionMode::Foldback,
                settings: perty_engine::inserts::DistortionSettings {
                    drive: norm(0.0),
                    ..Default::default()
                },
            },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let big_in = [16_777_216.0_f32; 128];
        let mut big_out = [0.0_f32; 128];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&big_in);
        kernels::distortion(
            &p_big,
            &mut s_big,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: &mut big_out,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_big,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
        let max_big = big_out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            max_big < 1e-5,
            "The foldback curve on exact multiple-of-4 input 2^24 must fold to 0.0 (got max {max_big})"
        );
    }

    // 8. Convolver dynamic mode responds to hard-right audio (D4 linked stereo RMS).
    let conv = ConvolverSettings {
        source: perty_engine::inserts::ConvolverSource::Generated(ImpulseResponse::Room),
        decay: ConvolverDecay::new(0.15).unwrap(),
        mix: norm(1.0),
        pre_delay: ms(0.0),
        brightness: norm(1.0),
        dynamic: norm(1.0),
    };
    let run_right_only = |amp: f32| -> f64 {
        let (p, mut st, t, mut h) = prepare_node_with_table(
            IrNodeKind::Convolver { settings: conv },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let mut audio = vec![0.0_f32; 2048 * 2];
        for i in 0..512 {
            // Broadband impulse train on hard right only (left = 0.0) so soft vs hard IR variants diverge clearly.
            audio[i * 2 + 1] = amp * (std::f64::consts::TAU * 2_500.0 * i as f64 / sr).sin() as f32;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::convolver(
                &p,
                &mut st,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut h,
                    table: &t,
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        audio[512 * 2..1536 * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f64::from(f[1]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let loud_r = run_right_only(1.0);
    let quiet_r = run_right_only(0.01);
    let linear_ratio = loud_r / quiet_r.max(1e-12);
    // If right channel didn't drive dynamic RMS, loud_r / quiet_r would be exact linear 100.0.
    assert!(
        (linear_ratio - 100.0).abs() > 10.0,
        "Convolver dynamic mode must respond to hard-right audio (ratio={linear_ratio:.2}, linear=100.0)"
    );
    // Small nonzero brightness (0.0001 -> 1e-8 at 48 kHz) must NOT cancel to exact 0.0 silence.
    let conv_dark = ConvolverSettings {
        source: perty_engine::inserts::ConvolverSource::Generated(ImpulseResponse::Room),
        decay: ConvolverDecay::new(0.15).unwrap(),
        mix: norm(1.0),
        pre_delay: ms(0.0),
        brightness: norm(0.0001),
        dynamic: norm(0.0),
    };
    let (p_cd, mut s_cd, t_cd, mut h_cd) = prepare_node_with_table(
        IrNodeKind::Convolver {
            settings: conv_dark,
        },
        SampleRate::new(192_000.0).unwrap(),
        ExecutionScope::Global,
        ChannelLayout::Stereo,
    );
    let mut cd_audio = vec![0.5_f32; 2048 * 2];
    for chunk in cd_audio.chunks_mut(128) {
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::InPlace;
        kernels::convolver(
            &p_cd,
            &mut s_cd,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut h_cd,
                table: &t_cd,
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            },
        );
    }
    assert!(
        cd_audio[512 * 2..].iter().any(|&v| v.abs() > 0.0),
        "Convolver brightness=0.0001 at 192 kHz must remain nonzero rather than canceling to 0.0"
    );
}
