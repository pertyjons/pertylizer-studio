//! Stage 2D integration tests: stereo carrier/modulator Vocoder.

use perty_engine::compile::{RenderConfig, compile};
use perty_engine::controller::BipolarValue;
use perty_engine::inserts::VocoderSettings;
use perty_engine::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use perty_engine::offline::render_offline;
use perty_engine::profile::HostProfile;
use perty_engine::quantities::{
    Amplitude, ChannelLayout, Hertz, Milliseconds, NormalizedValue, SampleRate,
};
use perty_engine::time::{FrameCount, PlanPosition};
use perty_engine::voice::StepCount;

fn harness_profile(rate_hz: f32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(rate_hz).unwrap(),
        FrameCount::new(256),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

fn render_stereo(ir: &GraphIr, rate_hz: f32, frames: u64) -> Vec<f32> {
    let config = RenderConfig::new(harness_profile(rate_hz));
    let plan = compile(ir, &config).into_plan().unwrap();
    render_offline(plan, FrameCount::new(frames), PlanPosition::ZERO, &[]).unwrap()
}

fn rms_channel(stereo: &[f32], ch: usize, skip_frames: usize) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0_usize;
    for frame in stereo.as_chunks::<2>().0.iter().skip(skip_frames) {
        let s = f64::from(frame[ch]);
        sum += s * s;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64).sqrt() as f32
    }
}

fn rms_diff_lr(stereo: &[f32], skip_frames: usize) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0_usize;
    for frame in stereo.as_chunks::<2>().0.iter().skip(skip_frames) {
        let d = f64::from(frame[0] - frame[1]);
        sum += d * d;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64).sqrt() as f32
    }
}

fn build_vocoder_ir(
    carrier_l_hz: f32,
    carrier_r_hz: f32,
    modulator_hz: Option<f32>,
    modulator_amp: f32,
    settings: VocoderSettings,
) -> GraphIr {
    let osc_l = NodeId::new(1);
    let osc_r = NodeId::new(2);
    let pan_l = NodeId::new(3);
    let pan_r = NodeId::new(4);
    let carrier_sum = NodeId::new(5);
    let vocoder = NodeId::new(6);
    let output = NodeId::new(7);

    let mut b = GraphIr::builder()
        .node(
            osc_l,
            IrNodeKind::Sine {
                frequency: Hertz::new(carrier_l_hz).unwrap(),
                amplitude: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            osc_r,
            IrNodeKind::Sine {
                frequency: Hertz::new(carrier_r_hz).unwrap(),
                amplitude: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            pan_l,
            IrNodeKind::Balance {
                level: Amplitude::UNITY,
                pan: BipolarValue::new(-1.0).unwrap(),
                muted: false,
            },
            ExecutionScope::Global,
        )
        .node(
            pan_r,
            IrNodeKind::Balance {
                level: Amplitude::UNITY,
                pan: BipolarValue::new(1.0).unwrap(),
                muted: false,
            },
            ExecutionScope::Global,
        )
        .node(carrier_sum, IrNodeKind::Mix, ExecutionScope::Global)
        .node(
            vocoder,
            IrNodeKind::Vocoder { settings },
            ExecutionScope::Global,
        )
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (osc_l, PortId::FIRST),
            (pan_l, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (osc_r, PortId::FIRST),
            (pan_r, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (pan_l, PortId::FIRST),
            (carrier_sum, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (pan_r, PortId::FIRST),
            (carrier_sum, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (carrier_sum, PortId::FIRST),
            (vocoder, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (vocoder, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        );

    if let Some(mod_hz) = modulator_hz {
        let mod_osc = NodeId::new(8);
        b = b
            .node(
                mod_osc,
                IrNodeKind::Sine {
                    frequency: Hertz::new(mod_hz).unwrap(),
                    amplitude: Amplitude::new(modulator_amp).unwrap(),
                },
                ExecutionScope::Global,
            )
            .connect(
                (mod_osc, PortId::FIRST),
                (vocoder, PortId::new(1)),
                SignalDomain::Audio,
            );
    }

    b.build().unwrap()
}

#[test]
fn vocoder_preserves_stereo_carrier_separation_and_external_sidechain_shaping() {
    let ext_settings = VocoderSettings {
        order: StepCount::new(16),
        window_size: Milliseconds::new(20.0).unwrap(),
        mix: NormalizedValue::MAX,
        sidechain_enabled: true,
    };

    // 1. Distinct stereo carriers (220 Hz left, 660 Hz right) modulated by an external 440 Hz tone.
    let ir_ext = build_vocoder_ir(220.0, 660.0, Some(440.0), 0.7, ext_settings);
    let audio_ext = render_stereo(&ir_ext, 48_000.0, 4_096);
    assert!(audio_ext.iter().all(|s| s.is_finite()));
    let rms_l = rms_channel(&audio_ext, 0, 1_536);
    let rms_r = rms_channel(&audio_ext, 1, 1_536);
    let diff = rms_diff_lr(&audio_ext, 1_536);
    assert!(
        rms_l > 1e-2 && rms_r > 1e-2,
        "external vocoder must produce audible stereo output (L={rms_l}, R={rms_r})"
    );
    assert!(
        diff > 1e-2,
        "vocoder must preserve distinct stereo carrier channels instead of summing to mono (L-R RMS={diff})"
    );

    // 2. External sidechain with silent modulator must gate the carrier smoothly to near zero.
    let ir_silent_mod = build_vocoder_ir(220.0, 660.0, Some(440.0), 0.0, ext_settings);
    let audio_silent = render_stereo(&ir_silent_mod, 48_000.0, 4_096);
    let silent_l = rms_channel(&audio_silent, 0, 2_048);
    let silent_r = rms_channel(&audio_silent, 1, 2_048);
    assert!(
        silent_l < 1e-4 && silent_r < 1e-4,
        "silent external modulator must gate carrier to near zero (L={silent_l}, R={silent_r})"
    );

    // 3. Internal mode (`sidechain_enabled: false`) self-modulates even when unpatched and
    //    preserves stereo carrier separation.
    let int_settings = VocoderSettings {
        sidechain_enabled: false,
        ..ext_settings
    };
    let ir_int = build_vocoder_ir(220.0, 660.0, None, 0.0, int_settings);
    let audio_int = render_stereo(&ir_int, 48_000.0, 4_096);
    assert!(audio_int.iter().all(|s| s.is_finite()));
    let int_l = rms_channel(&audio_int, 0, 1_536);
    let int_r = rms_channel(&audio_int, 1, 1_536);
    let int_diff = rms_diff_lr(&audio_int, 1_536);
    assert!(
        int_l > 1e-2 && int_r > 1e-2 && int_diff > 1e-2,
        "internal self-modulate must remain audible and stereo (L={int_l}, R={int_r}, diff={int_diff})"
    );

    // 4. External modulator shapes the carrier differently than internal self-modulation.
    let max_delta = audio_ext[3_072..]
        .iter()
        .zip(&audio_int[3_072..])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_delta > 1e-2,
        "external modulator must produce distinct spectral shaping vs internal mode (delta={max_delta})"
    );
}

#[test]
fn vocoder_dry_mix_and_extreme_bounds_stay_finite() {
    let dry_settings = VocoderSettings {
        order: StepCount::new(16),
        window_size: Milliseconds::new(20.0).unwrap(),
        mix: NormalizedValue::ZERO,
        sidechain_enabled: true,
    };
    let dry_a = render_stereo(
        &build_vocoder_ir(220.0, 660.0, Some(440.0), 0.7, dry_settings),
        48_000.0,
        1_024,
    );
    let dry_b = render_stereo(
        &build_vocoder_ir(220.0, 660.0, Some(440.0), 0.0, dry_settings),
        48_000.0,
        1_024,
    );
    assert_eq!(
        dry_a, dry_b,
        "mix = 0.0 must pass the dry stereo carrier cleanly regardless of modulator"
    );

    for (order, window_ms) in [(4, 5.0), (32, 50.0)] {
        let settings = VocoderSettings {
            order: StepCount::new(order),
            window_size: Milliseconds::new(window_ms).unwrap(),
            mix: NormalizedValue::MAX,
            sidechain_enabled: true,
        };
        let audio = render_stereo(
            &build_vocoder_ir(180.0, 540.0, Some(330.0), 0.8, settings),
            48_000.0,
            4_096,
        );
        assert!(
            audio.iter().all(|s| s.is_finite() && s.abs() < 4.0),
            "vocoder order={order}, window={window_ms} ms must stay finite and bounded"
        );
    }
}

#[test]
fn vocoder_lattice_stays_bounded_on_tonal_order32_and_tracks_loud_modulator() {
    // 1. Codex H1 regression: 48 kHz, order 32, 50 ms, 400 Hz carrier + 3000 Hz tonal modulator
    //    across multiple consecutive 50 ms windows must remain tightly bounded (no direct-form spike).
    let settings = VocoderSettings {
        order: StepCount::new(32),
        window_size: Milliseconds::new(50.0).unwrap(),
        mix: NormalizedValue::MAX,
        sidechain_enabled: true,
    };
    let ir = build_vocoder_ir(400.0, 400.0, Some(3_000.0), 0.5, settings);
    let audio = render_stereo(&ir, 48_000.0, 12_000);
    let peak = audio.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    let steady_rms = rms_channel(&audio, 0, 6_000);
    assert!(
        audio.iter().all(|s| s.is_finite()) && peak < 2.0,
        "order-32 tonal vocoder must stay strictly bounded without resonant spikes (peak={peak})"
    );
    assert!(
        steady_rms > 0.1,
        "order-32 tonal vocoder must remain audible (rms={steady_rms})"
    );

    // 2. Claude M1 regression: a loud external modulator stepping +12 dB over a quiet carrier
    //    (0.1) must track the modulator's dynamics instead of saturating at 1.0 attenuation.
    let quiet_carrier_ir = |mod_amp: f32| {
        let car = NodeId::new(1);
        let mod_osc = NodeId::new(2);
        let voc = NodeId::new(3);
        let out = NodeId::new(4);
        GraphIr::builder()
            .node(
                car,
                IrNodeKind::Sine {
                    frequency: Hertz::new(220.0).unwrap(),
                    amplitude: Amplitude::new(0.1).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                mod_osc,
                IrNodeKind::Sine {
                    frequency: Hertz::new(440.0).unwrap(),
                    amplitude: Amplitude::new(mod_amp).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                voc,
                IrNodeKind::Vocoder { settings },
                ExecutionScope::Global,
            )
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (car, PortId::FIRST),
                (voc, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (mod_osc, PortId::FIRST),
                (voc, PortId::new(1)),
                SignalDomain::Audio,
            )
            .connect(
                (voc, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap()
    };
    let low_mod = render_stereo(&quiet_carrier_ir(0.125), 48_000.0, 12_000);
    let high_mod = render_stereo(&quiet_carrier_ir(0.5), 48_000.0, 12_000);
    let low_rms = rms_channel(&low_mod, 0, 6_000);
    let high_rms = rms_channel(&high_mod, 0, 6_000);
    let ratio = high_rms / low_rms.max(1e-6);
    assert!(
        (3.5..=4.5).contains(&ratio),
        "+12 dB modulator step over quiet carrier must scale output by ~4x (low={low_rms}, high={high_rms}, ratio={ratio})"
    );

    // 3. Hard-left-only carrier keeps right output strictly silent (true stereo isolation).
    let car_l = NodeId::new(1);
    let pan_l = NodeId::new(2);
    let mod_osc = NodeId::new(3);
    let voc = NodeId::new(4);
    let out = NodeId::new(5);
    let hard_left = GraphIr::builder()
        .node(
            car_l,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).unwrap(),
                amplitude: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            pan_l,
            IrNodeKind::Balance {
                level: Amplitude::UNITY,
                pan: BipolarValue::new(-1.0).unwrap(),
                muted: false,
            },
            ExecutionScope::Global,
        )
        .node(
            mod_osc,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).unwrap(),
                amplitude: Amplitude::new(0.5).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            voc,
            IrNodeKind::Vocoder { settings },
            ExecutionScope::Global,
        )
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (car_l, PortId::FIRST),
            (pan_l, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (pan_l, PortId::FIRST),
            (voc, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (mod_osc, PortId::FIRST),
            (voc, PortId::new(1)),
            SignalDomain::Audio,
        )
        .connect(
            (voc, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let hard_left_audio = render_stereo(&hard_left, 48_000.0, 6_000);
    assert!(rms_channel(&hard_left_audio, 0, 3_000) > 0.05);
    assert!(
        rms_channel(&hard_left_audio, 1, 3_000) < 1e-6,
        "hard-left carrier must leave right channel strictly silent"
    );
}

#[test]
fn beat_detector_cubic_threshold_curve() {
    use perty_engine::voice::BeatDetectorSettings;

    let build = |amp: f32, sensitivity: f32| {
        let src = NodeId::new(1);
        let beat = NodeId::new(2);
        let one = NodeId::new(3);
        let amp_node = NodeId::new(4);
        let out = NodeId::new(5);
        GraphIr::builder()
            .node(
                src,
                IrNodeKind::Constant {
                    level: Amplitude::new(amp).unwrap(),
                },
                ExecutionScope::Global,
            )
            .node(
                beat,
                IrNodeKind::BeatDetector {
                    settings: BeatDetectorSettings {
                        sensitivity: NormalizedValue::new(sensitivity).unwrap(),
                        filter_freq: Hertz::new(200.0).unwrap(),
                        hold_time: Milliseconds::new(20.0).unwrap(),
                    },
                },
                ExecutionScope::Global,
            )
            .node(
                one,
                IrNodeKind::Constant {
                    level: Amplitude::UNITY,
                },
                ExecutionScope::Global,
            )
            .node(amp_node, IrNodeKind::Amplifier, ExecutionScope::Global)
            .node(out, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (src, PortId::FIRST),
                (beat, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (one, PortId::FIRST),
                (amp_node, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (beat, PortId::new(1)),
                (amp_node, PortId::new(1)),
                SignalDomain::Control,
            )
            .connect(
                (amp_node, PortId::FIRST),
                (out, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap()
    };

    // Cubic curve: sens 0.0 -> 0.60, sens 0.5 -> 0.11, sens 1.0 -> 0.04.
    let gate_level = |amp: f32, sens: f32| {
        let audio = render_stereo(&build(amp, sens), 48_000.0, 2_048);
        audio[audio.len() - 2]
    };
    assert_eq!(gate_level(0.40, 0.0), 0.0, "0.40 < 0.60 at sensitivity 0.0");
    assert_eq!(gate_level(0.70, 0.0), 1.0, "0.70 > 0.60 at sensitivity 0.0");
    assert_eq!(gate_level(0.08, 0.5), 0.0, "0.08 < 0.11 at sensitivity 0.5");
    assert_eq!(gate_level(0.15, 0.5), 1.0, "0.15 > 0.11 at sensitivity 0.5");
    assert_eq!(gate_level(0.02, 1.0), 0.0, "0.02 < 0.04 at sensitivity 1.0");
    assert_eq!(gate_level(0.06, 1.0), 1.0, "0.06 > 0.04 at sensitivity 1.0");
}
