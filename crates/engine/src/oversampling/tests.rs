use super::hot::render;
use super::*;
use std::f64::consts::TAU;

#[derive(Default)]
struct Converter {
    position: DecimatorPosition,
    history: Vec<f32>,
}

fn one_frame(decimator: &mut Converter, rate: InstrumentRate, x: [f32; 4]) -> f32 {
    decimator.history.resize(rate.history(), 0.0);
    let mut output = [0.0];
    render(
        rate,
        &mut decimator.position,
        &mut decimator.history,
        1,
        &x[..rate.factor()],
        &mut output,
    );
    output[0]
}

#[test]
fn compensation_aligns_a_dry_impulse_with_the_converted_voice_sum() {
    use crate::compile::{RenderConfig, compile};
    use crate::ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, PlanDeclarations, PortId, SignalDomain,
    };
    use crate::latency::CompensationPolicy;
    use crate::quantities::{ChannelLayout, Seconds};
    use crate::time::PlanPosition;
    let config = RenderConfig::new(
        crate::profile::HostProfile::harness(
            SampleRate::new(48_000.0).unwrap(),
            FrameCount::new(512),
            ChannelLayout::Stereo,
        )
        .unwrap(),
    );
    for rate in [InstrumentRate::Double, InstrumentRate::Quadruple] {
        let wet = NodeId::new(1);
        let dry = NodeId::new(2);
        let merge = NodeId::new(3);
        let out = NodeId::new(4);
        let gate = NodeId::new(5);
        let mut reference = Converter::default();
        let phase = 13;
        let response: Vec<_> = (0..128)
            .map(|frame| {
                one_frame(
                    &mut reference,
                    rate,
                    [if frame == phase { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
                )
            })
            .collect();
        for policy in [CompensationPolicy::Decline, CompensationPolicy::Compensate] {
            let click = IrNodeKind::Impulse {
                position: PlanPosition::new(13),
            };
            let mut graph = GraphIr::builder()
                .declaring(PlanDeclarations {
                    compensation: policy,
                    stealing: crate::ir::StealingPolicy::Oldest {
                        fade: FrameCount::new(4),
                    },
                    note_producers: vec![crate::ir::NoteProducerDeclaration {
                        compiled: true,
                        simultaneous_notes: crate::quantities::HeldNoteCount::measured(1),
                        simultaneous_holds: crate::quantities::EventCount::NONE,
                    }],
                    ..Default::default()
                })
                .instrument_scope(
                    ExecutionScope::Voice,
                    crate::tuning::PreparedTuning::equal_temperament().unwrap(),
                    Seconds::ZERO,
                    rate,
                )
                .node(
                    gate,
                    IrNodeKind::Envelope {
                        attack: Seconds::ZERO,
                        decay: Seconds::ZERO,
                        release: Seconds::ZERO,
                        sustain: crate::quantities::NormalizedValue::FULL,
                        velocity_sensitivity: crate::quantities::NormalizedValue::ZERO,
                        shaping: crate::voice::EnvelopeShaping::LINEAR,
                    },
                    ExecutionScope::Voice,
                )
                .node(wet, click, ExecutionScope::Voice)
                .node(dry, click, ExecutionScope::Global)
                .node(merge, IrNodeKind::Mix, ExecutionScope::Global)
                .node(out, IrNodeKind::Output, ExecutionScope::Global);
            for (from, to) in [(wet, merge), (dry, merge), (merge, out)] {
                graph = graph.connect(
                    (from, PortId::FIRST),
                    (to, PortId::FIRST),
                    SignalDomain::Audio,
                );
            }
            let plan = compile(&graph.build().unwrap(), &config)
                .into_plan()
                .unwrap();
            assert_eq!(plan.path_latencies().output(), rate.latency());
            // The envelope contributes an unbounded release declaration.
            assert_eq!(plan.declared_tail(), None);
            assert!(
                plan.path_latencies()
                    .edges()
                    .iter()
                    .any(|edge| edge.skew() == rate.latency())
            );
            let audio = crate::offline::render_offline(
                plan.clone(),
                FrameCount::new(128),
                PlanPosition::ZERO,
                &[],
            )
            .unwrap();
            let slot = plan.resolve_note(gate).unwrap();
            let onset = |at, key| {
                crate::offline::OfflineEvent::new(
                    crate::time::SampleTime::new(at),
                    crate::schedule::CompiledPayload::NoteOn {
                        slot,
                        key: crate::quantities::MidiNote::new(key).unwrap(),
                        velocity: crate::quantities::Velocity::FULL,
                    },
                )
            };
            let stolen = crate::offline::render_offline(
                plan,
                FrameCount::new(128),
                PlanPosition::ZERO,
                &[onset(0, 60), onset(14, 62)],
            )
            .unwrap();
            assert_eq!(
                stolen, audio,
                "the converter keeps the impulse from frame 13 across the physical voice reset at frame 18"
            );
            let delay = if policy == CompensationPolicy::Compensate {
                rate.latency().as_usize().unwrap()
            } else {
                0
            };
            for (frame, (pair, filtered)) in
                audio.as_chunks::<2>().0.iter().zip(&response).enumerate()
            {
                let expected = filtered + if frame == phase + delay { 1.0 } else { 0.0 };
                assert_eq!(pair, &[expected, expected], "{rate:?} {policy:?} {frame}");
            }
        }
    }
}

#[test]
fn instrument_refusals_identify_the_crossing_edge_and_overrate_scope() {
    use crate::diagnostics::CompileError;
    use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
    use crate::quantities::Seconds;
    let outside = NodeId::new(1);
    let inside = NodeId::new(2);
    let rate = InstrumentRate::Quadruple;
    let graph = GraphIr::builder()
        .instrument_scope(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            rate,
        )
        .node(outside, IrNodeKind::Mix, ExecutionScope::Global)
        .node(inside, IrNodeKind::Mix, ExecutionScope::Voice)
        .connect(
            (outside, PortId::FIRST),
            (inside, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    let base = SampleRate::new(48_000.0).unwrap();
    assert_eq!(
        validate(&graph, base),
        Err(CompileError::InstrumentRateCrossing {
            edge: graph.edges()[0].id(),
            from: outside,
            to: inside
        })
    );
    let base = SampleRate::new(48_001.0).unwrap();
    assert_eq!(
        validate(&graph, base),
        Err(CompileError::InstrumentRate {
            scope: ExecutionScope::Voice,
            rate,
            base
        })
    );
}

#[test]
fn host_input_and_global_voice_allocation_refuse_before_lowering() {
    use crate::diagnostics::CompileError;
    use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, VoiceAllocation};
    use crate::quantities::{Gain, Seconds};
    let rate = SampleRate::new(48_000.0).unwrap();
    let node = NodeId::new(1);
    let tuning = crate::tuning::PreparedTuning::equal_temperament().unwrap();
    let input = GraphIr::builder()
        .instrument_scope(
            ExecutionScope::Voice,
            tuning.clone(),
            Seconds::ZERO,
            InstrumentRate::Double,
        )
        .node(
            node,
            IrNodeKind::AudioInput {
                settings: crate::voice::AudioInputSettings { level: Gain::UNITY },
            },
            ExecutionScope::Voice,
        )
        .build()
        .unwrap();
    assert_eq!(
        validate(&input, rate),
        Err(CompileError::InstrumentAudioInput { node })
    );
    let shared = GraphIr::builder()
        .instrument_performance(
            ExecutionScope::Global,
            tuning,
            Seconds::ZERO,
            InstrumentRate::Base,
            VoiceAllocation::Mono,
        )
        .node(node, IrNodeKind::Mix, ExecutionScope::Global)
        .build()
        .unwrap();
    assert_eq!(
        shared.validate_unison(),
        Err(CompileError::AllocationScope {
            scope: ExecutionScope::Global
        })
    );
}

#[test]
fn effective_rate_accepts_the_ceiling_and_refuses_the_next_rate() {
    for rate in [
        InstrumentRate::Base,
        InstrumentRate::Double,
        InstrumentRate::Quadruple,
    ] {
        let maximum = 192_000.0 / f32::from(u8::try_from(rate.factor()).unwrap());
        let base = SampleRate::new(maximum).unwrap();
        assert_eq!(rate.effective(base), Some(SampleRate::MAX_SUPPORTED));
        assert!(
            rate.effective(SampleRate::new(base.as_f32() + 1.0).unwrap())
                .is_none()
        );
    }
}

#[test]
fn every_decimation_phase_meets_the_delay_tail_dc_and_alias_contract() {
    for rate in [InstrumentRate::Double, InstrumentRate::Quadruple] {
        let factor = rate.factor();
        let tail = usize::try_from(rate.tail().as_u64()).unwrap();
        let mut response = vec![0.0; (tail + 1) * factor];
        let mut decimator = Converter::default();
        for phase in 0..factor {
            decimator = Converter::default();
            for n in 0..=tail + 2 {
                let mut input = [0.0; 4];
                if n == 0 {
                    input[phase] = 1.0;
                }
                let out = one_frame(&mut decimator, rate, input);
                let lag = n * factor + factor - 1 - phase;
                if n <= tail {
                    response[lag] = f64::from(out);
                } else {
                    assert_eq!(out, 0.0);
                }
            }
        }
        let last = response.iter().rposition(|v| *v != 0.0).unwrap();
        assert_eq!(last / factor, tail);
        let delay = usize::try_from(rate.latency().as_u64()).unwrap() * factor + factor - 1;
        assert_eq!(last, 2 * delay);
        for (a, b) in response[..=last].iter().zip(response[..=last].iter().rev()) {
            assert!((a - b).abs() < 1e-8);
        }
        for _ in 0..=tail {
            one_frame(&mut decimator, rate, [1.0; 4]);
        }
        assert!((one_frame(&mut decimator, rate, [1.0; 4]) - 1.0).abs() <= 1e-5);

        // Evaluate the measured impulse response with the group delay
        // removed. Check the folded frequency for every stopband interval.
        let f = f64::from(u32::try_from(factor).unwrap());
        for bin in 0..=32_000 {
            let frequency = f * f64::from(bin) / 64_000.0;
            let omega = TAU * frequency / f;
            let mut gain = response[delay];
            for offset in 1..=delay {
                gain += (response[delay - offset] + response[delay + offset])
                    * (omega * f64::from(u32::try_from(offset).unwrap())).cos();
            }
            let db = 20.0 * gain.abs().log10();
            assert!(db <= 0.01, "{rate:?} gain at {frequency}: {db}");
            if frequency <= 0.42 {
                assert!(db >= -0.01, "{rate:?} passband at {frequency}: {db}");
            } else if frequency > 0.5 && (frequency - frequency.round()).abs() <= 0.42 {
                assert!(db <= -96.0, "{rate:?} alias at {frequency}: {db}");
            }
        }
    }
}
