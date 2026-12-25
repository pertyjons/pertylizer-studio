//! Core V2 YAMS benchmark harness (64-frame quanta, real multi-voice, oversampling,
//! distinct stereo L/R, local parameter ramps, resets, and native Rust baselines).
//!
//! Run with:
//!   cargo run --release -p perty_engine --example yams_v2_bench

use std::hint::black_box;
use std::time::Instant;

use perty_engine::{
    compile::{RenderConfig, compile},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    oversampling::InstrumentRate,
    plan::CompiledPlan,
    profile::HostProfile,
    publish::PublicationArbiter,
    quantities::{
        Amplitude, ChannelLayout, EventCount, HeldNoteCount, Hertz, MidiNote, NormalizedValue,
        ParameterValue, SampleRate, Seconds, Velocity,
    },
    render::{AudioBlockMut, Renderer, TimedEvents},
    schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent},
    script::{
        ProjectSeed, ScriptBinding, ScriptChannel, ScriptIdentity, ScriptSource, ScriptStateId,
    },
    stream::StreamControl,
    time::{FrameCount, PlanPosition, QUANTUM_FRAMES, SampleTime, StreamAnchor},
    tuning::PreparedTuning,
};
use perty_script::AudioInputChannel;

const SAMPLE_RATE: f32 = 48_000.0;
const QUANTUM: usize = QUANTUM_FRAMES as usize;
const RUNS: usize = 5;
const QUANTA_PER_RUN: usize = 1_024; // 65,536 frames (~1.37 s) per timed run
const WARMUP_QUANTA: usize = 32;

const SRC_L: NodeId = NodeId::new(1);
const SRC_R: NodeId = NodeId::new(2);
const ENVELOPE: NodeId = NodeId::new(3);
const SCRIPT: NodeId = NodeId::new(10);
const OUTPUT: NodeId = NodeId::new(20);

fn sr(hz: f32) -> SampleRate {
    SampleRate::new(hz).expect("valid sample rate")
}

fn stereo_bindings() -> [ScriptBinding; 2] {
    [
        ScriptBinding {
            input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Left),
            source: ScriptSource::AudioSignal {
                node: SRC_L,
                port: PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            },
        },
        ScriptBinding {
            input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Right),
            source: ScriptSource::AudioSignal {
                node: SRC_R,
                port: PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            },
        },
    ]
}

fn mono_binding() -> [ScriptBinding; 1] {
    [ScriptBinding {
        input: perty_script::compile::SourceInput::AudioIn(AudioInputChannel::Left),
        source: ScriptSource::AudioSignal {
            node: SRC_L,
            port: PortId::FIRST,
            layout: ChannelLayout::Mono,
            channel: ScriptChannel::Left,
        },
    }]
}

fn build_audio_plan(
    source: &str,
    layout: ChannelLayout,
    scope: ExecutionScope,
    voices: u32,
    oversample: InstrumentRate,
    bindings: &[ScriptBinding],
) -> (
    CompiledPlan,
    usize,
    Option<(perty_engine::ir::ParameterId, f32, f32)>,
) {
    let base = sr(SAMPLE_RATE);
    let eff = oversample.effective(base).expect("effective rate");
    let mut id = ScriptIdentity::new(SCRIPT, ScriptStateId::new(1), ProjectSeed::new(42));
    let program = id
        .compile_audio(source, eff, layout, bindings)
        .unwrap_or_else(|e| panic!("compile_audio failed for `{source}`: {e:?}"));
    let ops = program.work().instructions().get() as usize;
    let first_param = program.parameters().first().map(|p| {
        (
            p.id,
            p.default.range().minimum(),
            p.default.range().maximum(),
        )
    });

    let mut builder = GraphIr::builder()
        .node(
            SRC_L,
            IrNodeKind::Sine {
                frequency: Hertz::new(220.0).expect("hz"),
                amplitude: Amplitude::new(0.7).expect("amp"),
            },
            scope,
        )
        .node(
            SRC_R,
            IrNodeKind::Sine {
                frequency: Hertz::new(330.0).expect("hz"),
                amplitude: Amplitude::new(0.5).expect("amp"),
            },
            scope,
        )
        .script(program, scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SCRIPT, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        );

    if scope.is_voice() {
        builder = builder
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .instrument_scope(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().expect("12-TET"),
                Seconds::ZERO,
                oversample,
            )
            .declaring(PlanDeclarations {
                held_notes: HeldNoteCount::measured(voices),
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(voices),
                    simultaneous_holds: EventCount::NONE,
                }],
                ..PlanDeclarations::default()
            });
    }

    let ir = builder.build().expect("valid GraphIr");
    let profile =
        HostProfile::harness(base, FrameCount::new(QUANTUM as u64), layout).expect("valid profile");
    let plan = compile(&ir, &RenderConfig::new(profile))
        .into_plan()
        .expect("plan admitted");
    (plan, ops, first_param)
}

#[derive(Debug, Clone, Copy)]
struct TimingStats {
    median_ns: f64,
    min_ns: f64,
    max_ns: f64,
    checksum: u64,
}

#[inline]
fn mix_sample(mut state: u64, sample: f32) -> u64 {
    state ^= u64::from(sample.to_bits()).wrapping_add(0x9e37_79b9_7f4a_7c15);
    state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    state ^ (state >> 31)
}

fn hash_buffer(mut state: u64, buffer: &[f32]) -> u64 {
    for &sample in buffer {
        state = mix_sample(state, sample);
    }
    state
}

fn measure_plan(
    plan: &CompiledPlan,
    layout: ChannelLayout,
    events: &[PlanEvent],
    quanta: usize,
) -> TimingStats {
    let channels = layout.channels();
    let mut buffer = vec![0.0f32; QUANTUM * channels];
    let mut samples_ns = Vec::with_capacity(RUNS);

    // Untimed full-output verification pass: digest every sample of every
    // channel across the entire measured interval in order.
    let final_checksum = {
        let (mut control, mut renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .expect("open stream");
        let mut digest = 0x243f_6a88_85a3_08d3_u64;
        if events.is_empty() {
            for _ in 0..WARMUP_QUANTA {
                renderer
                    .render(
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                        TimedEvents::EMPTY,
                    )
                    .expect("warmup");
            }
            for _ in 0..quanta {
                renderer
                    .render(
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                        TimedEvents::EMPTY,
                    )
                    .expect("render");
                digest = hash_buffer(digest, &buffer);
            }
        } else {
            let profile =
                HostProfile::harness(sr(SAMPLE_RATE), FrameCount::new(QUANTUM as u64), layout)
                    .expect("profile");
            let stream = AdmittedCompiledStream::admit(plan, events).expect("admit events");
            let mut scheduler =
                CompiledEventScheduler::prepare(&mut control, &stream).expect("scheduler");
            let mut arbiter = PublicationArbiter::prepare(&profile).expect("arbiter");
            for _ in 0..WARMUP_QUANTA {
                scheduler
                    .render(
                        &mut renderer,
                        &mut arbiter,
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                    )
                    .expect("warmup");
            }
            for _ in 0..quanta {
                scheduler
                    .render(
                        &mut renderer,
                        &mut arbiter,
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                    )
                    .expect("render");
                digest = hash_buffer(digest, &buffer);
            }
        }
        digest
    };

    for _run in 0..RUNS {
        let (mut control, mut renderer) = StreamControl::open(
            plan.clone(),
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .expect("open stream");

        if events.is_empty() {
            for _ in 0..WARMUP_QUANTA {
                renderer
                    .render(
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                        TimedEvents::EMPTY,
                    )
                    .expect("warmup");
            }
            let start = Instant::now();
            for _ in 0..quanta {
                renderer
                    .render(
                        AudioBlockMut::new(black_box(&mut buffer), QUANTUM, layout).expect("block"),
                        TimedEvents::EMPTY,
                    )
                    .expect("render");
                black_box(&buffer);
            }
            let elapsed = start.elapsed();
            let ns_per_frame = elapsed.as_nanos() as f64 / (quanta * QUANTUM) as f64;
            samples_ns.push(ns_per_frame);
        } else {
            let profile =
                HostProfile::harness(sr(SAMPLE_RATE), FrameCount::new(QUANTUM as u64), layout)
                    .expect("profile");
            let stream = AdmittedCompiledStream::admit(plan, events).expect("admit events");
            let mut scheduler =
                CompiledEventScheduler::prepare(&mut control, &stream).expect("scheduler");
            let mut arbiter = PublicationArbiter::prepare(&profile).expect("arbiter");
            for _ in 0..WARMUP_QUANTA {
                scheduler
                    .render(
                        &mut renderer,
                        &mut arbiter,
                        AudioBlockMut::new(&mut buffer, QUANTUM, layout).expect("block"),
                    )
                    .expect("warmup");
            }
            let start = Instant::now();
            for _ in 0..quanta {
                scheduler
                    .render(
                        &mut renderer,
                        &mut arbiter,
                        AudioBlockMut::new(black_box(&mut buffer), QUANTUM, layout).expect("block"),
                    )
                    .expect("render");
                black_box(&buffer);
            }
            let elapsed = start.elapsed();
            let ns_per_frame = elapsed.as_nanos() as f64 / (quanta * QUANTUM) as f64;
            samples_ns.push(ns_per_frame);
        }
    }

    samples_ns.sort_by(f64::total_cmp);
    TimingStats {
        median_ns: samples_ns[RUNS / 2],
        min_ns: samples_ns[0],
        max_ns: samples_ns[RUNS - 1],
        checksum: final_checksum,
    }
}

fn voice_note_events(plan: &CompiledPlan, voices: u32) -> Vec<PlanEvent> {
    let slot = plan.resolve_note(ENVELOPE).expect("voice note slot");
    (0..voices)
        .map(|i| {
            PlanEvent::new(
                PlanPosition::new(u64::from(i)),
                CompiledPayload::NoteOn {
                    slot,
                    key: MidiNote::new((48 + (i % 24)) as u8).expect("note"),
                    velocity: Velocity::FULL,
                },
            )
        })
        .collect()
}

fn report(label: &str, ops: usize, stats: TimingStats) {
    let core_pct = stats.median_ns * f64::from(SAMPLE_RATE) / 1e9 * 100.0;
    println!(
        "{label:<40} {ops:>3} ops  median {med:>7.2} ns/frame  [{min:>6.2}..{max:>6.2}]  {core_pct:>5.2}% core  chk={chk:016x}",
        med = stats.median_ns,
        min = stats.min_ns,
        max = stats.max_ns,
        chk = stats.checksum,
    );
}

fn native_reference_biquad() -> TimingStats {
    let mut in_buf = [0.0f32; QUANTUM];
    for (i, s) in in_buf.iter_mut().enumerate() {
        *s = ((i as f32) * 0.1).sin() * 0.7;
    }
    let mut out_buf = [0.0f32; QUANTUM];
    let mut samples_ns = Vec::with_capacity(RUNS);
    let mut checksum = 0x243f_6a88_85a3_08d3_u64;
    {
        let mut z1 = 0.0f32;
        let mut z2 = 0.0f32;
        for _ in 0..QUANTA_PER_RUN {
            for (o, &x) in out_buf.iter_mut().zip(in_buf.iter()) {
                let y = 0.2 * x + z1;
                z1 = 0.1 * x - 0.3 * y + z2;
                z2 = 0.05 * x - 0.15 * y;
                *o = y;
            }
            checksum = hash_buffer(checksum, &out_buf);
        }
    }
    for _run in 0..RUNS {
        let mut z1 = 0.0f32;
        let mut z2 = 0.0f32;
        let start = Instant::now();
        for _ in 0..QUANTA_PER_RUN {
            let src = black_box(&in_buf);
            for (o, &x) in out_buf.iter_mut().zip(src.iter()) {
                let y = 0.2 * x + z1;
                z1 = 0.1 * x - 0.3 * y + z2;
                z2 = 0.05 * x - 0.15 * y;
                *o = y;
            }
            black_box(&mut out_buf);
        }
        let elapsed = start.elapsed();
        samples_ns.push(elapsed.as_nanos() as f64 / (QUANTA_PER_RUN * QUANTUM) as f64);
    }
    samples_ns.sort_by(f64::total_cmp);
    TimingStats {
        median_ns: samples_ns[RUNS / 2],
        min_ns: samples_ns[0],
        max_ns: samples_ns[RUNS - 1],
        checksum,
    }
}

fn native_reference_stereo_widener() -> TimingStats {
    let mut in_l = [0.0f32; QUANTUM];
    let mut in_r = [0.0f32; QUANTUM];
    for i in 0..QUANTUM {
        in_l[i] = ((i as f32) * 0.1).sin() * 0.7;
        in_r[i] = ((i as f32) * 0.15).cos() * 0.5;
    }
    let mut out = [0.0f32; QUANTUM * 2];
    let mut samples_ns = Vec::with_capacity(RUNS);
    let mut checksum = 0x243f_6a88_85a3_08d3_u64;
    for _ in 0..QUANTA_PER_RUN {
        for i in 0..QUANTUM {
            let m = (in_l[i] + in_r[i]) * 0.5;
            let s = (in_l[i] - in_r[i]) * 0.5;
            out[i * 2] = m + s * 1.5;
            out[i * 2 + 1] = m - s * 1.5;
        }
        checksum = hash_buffer(checksum, &out);
    }
    for _run in 0..RUNS {
        let start = Instant::now();
        for _ in 0..QUANTA_PER_RUN {
            let l = black_box(&in_l);
            let r = black_box(&in_r);
            for i in 0..QUANTUM {
                let m = (l[i] + r[i]) * 0.5;
                let s = (l[i] - r[i]) * 0.5;
                out[i * 2] = m + s * 1.5;
                out[i * 2 + 1] = m - s * 1.5;
            }
            black_box(&mut out);
        }
        let elapsed = start.elapsed();
        samples_ns.push(elapsed.as_nanos() as f64 / (QUANTA_PER_RUN * QUANTUM) as f64);
    }
    samples_ns.sort_by(f64::total_cmp);
    TimingStats {
        median_ns: samples_ns[RUNS / 2],
        min_ns: samples_ns[0],
        max_ns: samples_ns[RUNS - 1],
        checksum,
    }
}

fn near_limit_script() -> String {
    // ~200 instructions, 2 states, pure arithmetic + tanh + state feedback.
    let mut s = String::from("state z1 = 0\nstate z2 = 0\nlet x = in\n");
    s.push_str("let a = (x + z1) * 0.5 + (x - z2) * 0.25\n");
    for i in 0..10 {
        s.push_str(&format!(
            "let t{i} = (a * 0.45 + z1 * 0.3 - z2 * 0.15) * (0.9 + 0.01 * {i})\n"
        ));
    }
    s.push_str(
        "let acc = t0 + t1 + t2 + t3 + t4 + t5 + t6 + t7 + t8 + t9\n\
         z1 = clamp(acc * 0.1 + z2 * 0.2, -1, 1)\n\
         z2 = clamp(z1 * 0.5 - x * 0.25, -1, 1)\n\
         out = tanh(z1 + z2)\n",
    );
    s
}

fn main() {
    println!(
        "Core V2 YAMS benchmark — {SAMPLE_RATE:.0} Hz, {QUANTUM}-frame quanta, \
         {QUANTA_PER_RUN} quanta/run × {RUNS} runs\n"
    );

    println!("=== Native Rust Reference Baselines ===");
    report("native biquad-ish (mono)", 0, native_reference_biquad());
    report(
        "native stereo widener (distinct L/R)",
        0,
        native_reference_stereo_widener(),
    );
    // No-script graph baseline (isolates Sine source + renderer overhead).
    {
        let ir = GraphIr::builder()
            .node(
                SRC_L,
                IrNodeKind::Sine {
                    frequency: Hertz::new(220.0).expect("hz"),
                    amplitude: Amplitude::new(0.7).expect("amp"),
                },
                ExecutionScope::Global,
            )
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SRC_L, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .expect("baseline IR");
        let profile = HostProfile::harness(
            sr(SAMPLE_RATE),
            FrameCount::new(QUANTUM as u64),
            ChannelLayout::Mono,
        )
        .expect("profile");
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("admit");
        let stats = measure_plan(&plan, ChannelLayout::Mono, &[], QUANTA_PER_RUN);
        report("V2 Sine->Output (no script baseline)", 0, stats);
    }
    println!();

    println!("=== Core V2 Global AudioScript (full renderer, 1x rate) ===");
    let mono = mono_binding();
    let stereo = stereo_bindings();
    let global_cases: Vec<(&str, String, ChannelLayout, &[ScriptBinding])> = vec![
        ("passthrough (out = in)", "out = in".into(), ChannelLayout::Mono, &mono),
        ("gain (out = in * 0.5)", "out = in * 0.5".into(), ChannelLayout::Mono, &mono),
        ("tanh waveshaper", "out = tanh(in * 4)".into(), ChannelLayout::Mono, &mono),
        ("hard-clip fold", "out = clamp(in * 3, -1, 1)".into(), ChannelLayout::Mono, &mono),
        (
            "one-pole lowpass (IIR)",
            "state y = 0\ny = y + 0.1 * (in - y)\nout = y".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "biquad-ish (2 states)",
            "state z1 = 0\nstate z2 = 0\nlet y = 0.2 * in + z1\nz1 = 0.1 * in - 0.3 * y + z2\nz2 = 0.05 * in - 0.15 * y\nout = y".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "stereo widener (distinct L/R)",
            "let m = (in_l + in_r) * 0.5\nlet s = (in_l - in_r) * 0.5\nout.left = m + s * 1.5\nout.right = m - s * 1.5".into(),
            ChannelLayout::Stereo,
            &stereo,
        ),
        (
            "smooth const 5ms + param ramp",
            "param drive = 1.5 [0.1, 4]\nlet d = smooth(drive, 5ms)\nout = tanh(in * d)".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "smooth dynamic time + param",
            "param t = 0.005 [0, 0.1]\nout = smooth(in, t)".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "random + phasor stateful",
            "let p = sin(phasor(110) * tau)\nlet r = rand_smooth(8)\nout = in * p * r + white() * 0.01".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "scale_snap (7-note scale)",
            "arr maj = [0, 2, 4, 5, 7, 9, 11]\nout = scale_snap(in * 24, maj) * 0.02".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "scale_snap (32-entry table)",
            "arr tbl = [0,0.3,0.7,1,1.4,1.8,2.1,2.5,3,3.3,3.7,4,4.4,4.8,5.1,5.5,6,6.3,6.7,7,7.4,7.8,8.1,8.5,9,9.3,9.7,10,10.4,10.8,11.1,11.5]\nout = scale_snap(in * 24, tbl) * 0.02".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "near-limit (~180 ops)",
            near_limit_script(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "comb delay line (delay d[256])",
            "delay d[256]\nlet y = in + delay_read(d, 128.5) * 0.5\ndelay_write(d, y)\nout = y".into(),
            ChannelLayout::Mono,
            &mono,
        ),
        (
            "dc_block + z1 + fold",
            "out = dc_block(fold(in * 2 + z1(in) * 0.5, -1, 1))".into(),
            ChannelLayout::Mono,
            &mono,
        ),
    ];

    for (label, src, layout, bindings) in &global_cases {
        let (plan, ops, first_param) = build_audio_plan(
            src,
            *layout,
            ExecutionScope::Global,
            1,
            InstrumentRate::Base,
            bindings,
        );
        // For parameterized scripts, schedule periodic automation events across
        // the *timed* interval (after WARMUP_QUANTA) so local parameter ramps
        // are actively executed during measurement.
        let events: Vec<PlanEvent> = if let Some((pid, lo, hi)) = first_param {
            let slot = plan.resolve_parameter(SCRIPT, pid).expect("param slot");
            let v0 = lo + (hi - lo) * 0.25;
            let v1 = lo + (hi - lo) * 0.75;
            let timed_start = (WARMUP_QUANTA * QUANTUM) as u64;
            let event_stride = ((QUANTA_PER_RUN * QUANTUM) / 64) as u64;
            (0u64..64)
                .map(|k| {
                    PlanEvent::new(
                        PlanPosition::new(timed_start + k * event_stride + 17),
                        CompiledPayload::SetParameter {
                            slot,
                            value: ParameterValue::new(if k % 2 == 0 { v0 } else { v1 })
                                .expect("val"),
                        },
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let stats = measure_plan(&plan, *layout, &events, QUANTA_PER_RUN);
        report(label, ops, stats);
    }

    println!("\n=== Core V2 Multi-Voice & Oversampling (biquad-ish, real voices) ===");
    let biquad_src = "state z1 = 0\nstate z2 = 0\nlet y = 0.2 * in + z1\nz1 = 0.1 * in - 0.3 * y + z2\nz2 = 0.05 * in - 0.15 * y\nout = y";
    for voices in [1u32, 8, 16] {
        for (rate_label, rate) in [
            ("1x", InstrumentRate::Base),
            ("2x", InstrumentRate::Double),
            ("4x", InstrumentRate::Quadruple),
        ] {
            if voices == 16 && rate == InstrumentRate::Quadruple {
                // Use fewer quanta so total wall time stays snappy.
                let (plan, ops, _) = build_audio_plan(
                    biquad_src,
                    ChannelLayout::Mono,
                    ExecutionScope::Voice,
                    voices,
                    rate,
                    &mono,
                );
                let events = voice_note_events(&plan, voices);
                let stats = measure_plan(&plan, ChannelLayout::Mono, &events, QUANTA_PER_RUN / 4);
                report(
                    &format!("biquad {voices:>2}v {rate_label} oversampling"),
                    ops,
                    stats,
                );
            } else {
                let (plan, ops, _) = build_audio_plan(
                    biquad_src,
                    ChannelLayout::Mono,
                    ExecutionScope::Voice,
                    voices,
                    rate,
                    &mono,
                );
                let events = voice_note_events(&plan, voices);
                let stats = measure_plan(&plan, ChannelLayout::Mono, &events, QUANTA_PER_RUN / 2);
                report(
                    &format!("biquad {voices:>2}v {rate_label} oversampling"),
                    ops,
                    stats,
                );
            }
        }
    }

    bench_production_reg_vm();
}

/// Isolated production 3-address Register VM microbenchmark (65,536 samples x 7 rounds),
/// reporting logical stack-IR ops, lowered `RegOp` count, live register count, and median ns/sample.
fn bench_production_reg_vm() {
    use perty_script::{EvalWorkspace, RegisterFile, compile::compile_rate_bound_audio_with_ast};

    const SR: f32 = 48_000.0;
    const DT: f32 = 1.0 / SR;
    const SEED: u64 = 0x5EED_CAFE;
    const BENCH_SAMPLES: usize = 65_536;
    const ROUNDS: usize = 7;

    let mut ring = [[0.0f32; 4]; 64];
    for (i, slot) in ring.iter_mut().enumerate() {
        let t = i as f32 / 64.0 * core::f32::consts::TAU;
        slot[0] = (t).sin() * 0.7;
        slot[1] = (t * 1.5 + 0.3).sin() * 0.5;
        slot[2] = 0.005 + (t * 0.5).sin().abs() * 0.02;
        slot[3] = 0.25;
    }

    let cases: Vec<(&str, String)> = vec![
        ("passthrough (out = in)", "out = in".into()),
        ("gain (out = in * 0.5)", "out = in * 0.5".into()),
        ("tanh waveshaper", "out = tanh(in * 4)".into()),
        ("hard-clip fold", "out = clamp(in * 3, -1, 1)".into()),
        (
            "one-pole lowpass (IIR)",
            "state y = 0\ny = y + 0.1 * (in - y)\nout = y".into(),
        ),
        (
            "biquad-ish (2 states)",
            "state z1 = 0\nstate z2 = 0\nlet y = 0.2 * in + z1\nz1 = 0.1 * in - 0.3 * y + z2\nz2 = 0.05 * in - 0.15 * y\nout = y".into(),
        ),
        (
            "stereo widener (distinct L/R)",
            "let m = (in_l + in_r) * 0.5\nlet s = (in_l - in_r) * 0.5\nout.left = m + s * 1.5\nout.right = m - s * 1.5".into(),
        ),
        (
            "smooth const 5ms + param",
            "param drive = 1.5 [0.1, 4]\nlet d = smooth(drive, 5ms)\nout = tanh(in * d)".into(),
        ),
        (
            "smooth dynamic time + param",
            "param t = 0.005 [0, 0.1]\nout = smooth(in, t)".into(),
        ),
        (
            "random + phasor stateful",
            "let p = sin(phasor(110) * tau)\nlet r = rand_smooth(8)\nout = in * p * r + white() * 0.01".into(),
        ),
        (
            "scale_snap (7-note scale)",
            "arr maj = [0, 2, 4, 5, 7, 9, 11]\nout = scale_snap(in * 24, maj) * 0.02".into(),
        ),
        ("near-limit (~180 ops)", near_limit_script()),
        (
            "comb delay line (delay d[256])",
            "delay d[256]\nlet y = in + delay_read(d, 128.5) * 0.5\ndelay_write(d, y)\nout = y".into(),
        ),
        (
            "dc_block + z1 + fold",
            "out = dc_block(fold(in * 2 + z1(in) * 0.5, -1, 1))".into(),
        ),
    ];

    println!(
        "\n=== Isolated Production 3-Address Register VM ({BENCH_SAMPLES} samples x {ROUNDS} rounds) ==="
    );
    println!(
        "{:<32} {:>7} {:>6} {:>4} {:>10} {:>10}",
        "workload", "log_ops", "reg_op", "regs", "median", "min"
    );
    for (label, src) in &cases {
        let (prog, ast, diags) = compile_rate_bound_audio_with_ast(src, SR);
        let prog = prog.unwrap_or_else(|| panic!("compile `{label}` failed: {diags:?}"));
        let mono_output = ast
            .outputs
            .iter()
            .any(|o| o.channel == perty_script::ast::OutChannel::Mono);
        let mut times = Vec::with_capacity(ROUNDS);
        let mut history = vec![0.0f32; prog.script.total_delay_samples()];
        for _ in 0..ROUNDS {
            let mut rf = RegisterFile::new_for(&prog.script, 0, SEED);
            let mut ws = EvalWorkspace::new();
            ws.prepare_for(&prog.script);
            let t0 = Instant::now();
            let mut acc = 0.0f32;
            for i in 0..BENCH_SAMPLES {
                let (l, r) = prog.script.eval_audio_sample_with_history(
                    black_box(&ring[i & 63]),
                    &mut rf,
                    DT,
                    mono_output,
                    &mut history,
                    &mut ws,
                );
                acc += l + r;
            }
            black_box(acc);
            times.push(t0.elapsed().as_nanos() as f64 / BENCH_SAMPLES as f64);
        }
        times.sort_by(f64::total_cmp);
        let med = times[times.len() / 2];
        let min = times[0];
        println!(
            "{label:<32} {:>7} {:>6} {:>4} {:>7.2} ns {:>7.2} ns",
            prog.script.admission().logical_instructions,
            prog.script.code().len(),
            prog.script.reg_count(),
            med,
            min
        );
    }
}
