//! The chaotic oscillator follows its attractor at every rate.
use super::*;
use perty_engine::voice::{ChaoticOscSettings, ChaoticSystem};

/// The least and the greatest of `out` and `out_y` over the last three quarters of a run.
fn ranges(
    system: ChaoticSystem,
    chaos: f32,
    hertz: f32,
    rate: SampleRate,
    turns: f32,
    fast: bool,
) -> [(f32, f32); 2] {
    let (prepared, mut state, mut history) = prepare_voice_control_node(
        IrNodeKind::ChaoticOsc {
            settings: ChaoticOscSettings {
                system,
                rate: Hertz::new(hertz).unwrap(),
                chaos: norm(chaos),
                depth: norm(1.0),
            },
        },
        rate,
    );
    let quanta = (turns / hertz * rate.as_f32() / 64.0) as usize;
    // Rate modulation at its top is two octaves up.
    let up = [1.0_f32; 64];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    if fast {
        inputs[1] = InputBuffer::Patched(&up);
    }
    let mut ranges = [(f32::INFINITY, f32::NEG_INFINITY); 2];
    for quantum in 0..quanta {
        let mut first = [0.0_f32; 64];
        let mut second = [0.0_f32; 64];
        kernels::chaotic_osc(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [Some(&mut second), None, None],
                out: &mut first,
                inputs,
                channels: ChannelLayout::Mono,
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
        for (range, samples) in ranges.iter_mut().zip([first, second]) {
            for sample in samples {
                assert!(sample.is_finite());
                assert!(
                    sample.abs() < 1.0,
                    "clipped: {system:?} {chaos} at {hertz} Hz"
                );
                if quantum >= quanta / 4 {
                    *range = (range.0.min(sample), range.1.max(sample));
                }
            }
        }
    }
    ranges
}

#[test]
fn the_chaotic_oscillator_moves_as_far_at_every_rate() {
    use ChaoticSystem::{Lorenz, Rossler};
    let normal = SampleRate::DVD_QUALITY;
    let slow = SampleRate::new(8_000.0).unwrap();
    for (system, chaos) in [
        (Rossler, 0.0),
        (Rossler, 0.5),
        (Rossler, 1.0),
        (Lorenz, 0.5),
        (Lorenz, 1.0),
    ] {
        for (hertz, rate) in [(1.0, normal), (20.0, normal), (20.0, slow)] {
            for fast in [false, true] {
                for (low, high) in ranges(system, chaos, hertz, rate, 100.0, fast) {
                    let told = format!("{system:?} {chaos} at {hertz} Hz: {low}..{high}");
                    assert!(low < -0.4 && high > 0.4, "too weak: {told}");
                }
            }
        }
    }
    // The smallest steps must add up to the same way as larger ones, and not round away.
    let top = SampleRate::new(192_000.0).unwrap();
    let way = |hertz| ranges(Rossler, 0.0, hertz, top, 0.1, false);
    for (slow, fast) in way(0.01).into_iter().zip(way(1.0)) {
        let apart = (slow.0 - fast.0).abs().max((slow.1 - fast.1).abs());
        assert!(apart < 0.000_01, "{slow:?} {fast:?}");
    }
    // Below its chaotic range the Lorenz system settles, but not at zero.
    let [(low, high), _] = ranges(Lorenz, 0.0, 20.0, normal, 400.0, false);
    assert!(high - low < 0.01 && low > 0.3, "{low}..{high}");
}
