//! `P08-S003`, `SOUND-INV-033`: what the crate's own tables say about the two insert kinds —
//! the report's charge against the renderer's allocation, and the declared timing.

use crate::compile::{RenderConfig, compile};
use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain};
use crate::profile::HostProfile;
use crate::quantities::{Amplitude, ChannelLayout, NormalizedValue, SampleRate, Seconds};
use crate::stream::StreamControl;
use crate::time::{FrameCount, PlanPosition, SampleTime, StreamAnchor};

const SOURCE: NodeId = NodeId::new(1);
const INSERT: NodeId = NodeId::new(2);
const OUTPUT: NodeId = NodeId::new(3);

fn rate() -> SampleRate {
    SampleRate::new(48_000.0).expect("a rate")
}

fn profile() -> HostProfile {
    HostProfile::harness(rate(), FrameCount::new(256), ChannelLayout::Stereo)
        .expect("the harness profile is valid")
}

fn delay() -> IrNodeKind {
    IrNodeKind::Delay {
        sync_division: None,
        mode: crate::inserts::DelayMode::Mono,
        settings: crate::inserts::DelaySettings {
            time_left: Seconds::new(0.25).expect("in range"),
            time_right: Seconds::new(0.25).expect("in range"),
            feedback: NormalizedValue::new(0.45).expect("in range"),
            mix: NormalizedValue::new(0.5).expect("a level"),
            high_cut: crate::quantities::Hertz::new(200.0 + 0.4 * 19_800.0).expect("a frequency"),
        },
    }
}

fn through(insert: IrNodeKind, scope: ExecutionScope) -> GraphIr {
    GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(0.25).expect("finite"),
            },
            ExecutionScope::Global,
        )
        .node(INSERT, insert, scope)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (INSERT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (INSERT, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a readable plan")
}

/// The report's mutable-bytes row charges the delay's history exactly as the renderer
/// allocates it: two lines of `2 s` at the rate, at stereo width, plus the per-record index —
/// the same equation the slot tests hold, with the history added on both sides.
#[test]
fn a_delays_history_is_charged_as_the_renderer_allocates_it() {
    let ir = through(delay(), ExecutionScope::Global);
    let outcome = compile(&ir, &RenderConfig::new(profile()));
    let reported = match outcome
        .report()
        .row(crate::report::ResourceField::MutableStateBytes)
        .expect("row")
        .requested()
    {
        crate::report::ResourceAmount::Bytes(bytes) => bytes.get(),
        other => panic!("mutable bytes: {other:?}"),
    };
    let plan = outcome.into_plan().expect("admits");
    let (_, renderer) = StreamControl::open(
        plan.clone(),
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("stream");
    assert_eq!(
        renderer.slot_bytes_held() as u64
            + renderer.slot_table_bytes_held() as u64
            + renderer.history_bytes_held() as u64
            + u64::from(renderer.prepared_record_count().get())
                * crate::node::state_bytes_per_node(),
        reported,
        "the history slab and its index are charged exactly"
    );
    // And the slab is what V1 keeps: `(2.0 × rate) as usize` frames per side, two sides.
    let line = crate::node::delay_line_frames(rate());
    assert_eq!(line, 96_000);
    assert_eq!(
        renderer.history_bytes_held(),
        line * 2 * size_of::<f32>()
            + renderer.prepared_record_count().get() as usize * size_of::<Box<[f32]>>(),
    );
    assert_eq!(
        crate::node::history_bytes(delay(), rate()),
        (line * 2 * size_of::<f32>()) as u64
    );
}

/// A delay in the voice scope keeps one line per instance: the charge and the allocation
/// both scale with the instance count.
#[test]
fn a_voice_scope_delay_keeps_one_line_per_instance() {
    use crate::ir::{NoteProducerDeclaration, PlanDeclarations};
    use crate::quantities::{EventCount, HeldNoteCount};
    let ir = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: crate::quantities::Hertz::new(440.0).expect("finite"),
                amplitude: Amplitude::new(0.5).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(INSERT, delay(), ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (INSERT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (INSERT, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().expect("prepares"),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(3),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(3),
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan");
    let outcome = compile(&ir, &RenderConfig::new(profile()));
    let reported = match outcome
        .report()
        .row(crate::report::ResourceField::MutableStateBytes)
        .expect("row")
        .requested()
    {
        crate::report::ResourceAmount::Bytes(bytes) => bytes.get(),
        other => panic!("mutable bytes: {other:?}"),
    };
    let plan = outcome.into_plan().expect("admits");
    let (_, renderer) = StreamControl::open(
        plan,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .expect("stream");
    let line = crate::node::delay_line_frames(rate());
    assert!(
        renderer.history_bytes_held() >= 3 * line * 2 * size_of::<f32>(),
        "three instances keep three pairs of lines"
    );
    assert_eq!(
        renderer.slot_bytes_held() as u64
            + renderer.slot_table_bytes_held() as u64
            + renderer.history_bytes_held() as u64
            + u64::from(renderer.prepared_record_count().get())
                * crate::node::state_bytes_per_node(),
        reported,
    );
}

#[test]
fn delay_impulses_reach_the_authored_frame_and_channel() {
    use crate::inserts::DelayMode;
    use crate::node::kernels::{self, InputBuffer, NodeIo, NodeState, PreparedNode};
    for mode in [DelayMode::Mono, DelayMode::Stereo, DelayMode::PingPong] {
        let delay = PreparedNode::Delay {
            mode,
            sync_division: None,
            settings: crate::inserts::DelaySettings {
                time_left: Seconds::new(0.01).unwrap(),
                time_right: Seconds::new(0.02).unwrap(),
                feedback: NormalizedValue::new(0.6).unwrap(),
                mix: NormalizedValue::FULL,
                high_cut: crate::quantities::Hertz::AUDIBLE_MAX,
            },
            rate: 1000.0,
            line: 2000,
        };
        let mut state = NodeState::initial(&delay);
        let mut history = vec![0.0; 4000];
        let mut dry = [0.0; 128];
        dry[0] = 1.0;
        let mut wet = [0.0; 128];
        let mut inputs = [InputBuffer::Unpatched; kernels::MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&dry);
        kernels::DELAY.run(
            &delay,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: Default::default(),
                out: &mut wet,
                channels: ChannelLayout::Stereo,
                inputs,
                timeline: crate::time::QuantumTimeline::linear(Some(PlanPosition::ZERO)),
                controls: &[],
                slots: &[],
                history: &mut history,
                table: &[],
                samples: &[],
                sampler_maps: Default::default(),
                scripts: Default::default(),
            },
        );
        assert!(wet[..20].iter().all(|&x| x == 0.0));
        assert!(wet[20] > 0.4);
        match mode {
            DelayMode::Mono => assert!(wet[41] > 0.4),
            DelayMode::Stereo => assert!(wet.as_chunks::<2>().0.iter().all(|pair| pair[1] == 0.0)),
            DelayMode::PingPong => {
                assert!(
                    wet[..61]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .all(|pair| pair[1] == 0.0)
                );
                assert!(wet[61] > 0.1);
                assert!(wet[80] > 0.01);
            }
        }
    }
}

#[test]
fn synced_tap_reads_step_and_linear_period_at_its_frame() {
    use crate::tempo::{Bpm, MusicalTick, TICKS_PER_QUARTER, TempoChange, TempoMap};
    use crate::time::{QuantumOffset, QuantumTimeline};
    let beat = u64::from(TICKS_PER_QUARTER);
    let initial = Bpm::new(120.0).unwrap();
    let map = TempoMap::new(
        initial,
        &[
            TempoChange::ramp(MusicalTick::new(beat), Bpm::new(60.0).unwrap()),
            TempoChange::step(MusicalTick::new(beat * 2), initial),
        ],
        rate(),
    )
    .unwrap();
    for (ticks, expected) in [
        (0, 0.5),
        (beat, 1.0),
        (beat + beat / 2, 0.75),
        (beat * 2, 0.5),
    ] {
        let position = map.position_of(MusicalTick::new(ticks)).unwrap();
        let timeline = QuantumTimeline::linear(Some(position)).with_delay_clock(Some(&map));
        assert_eq!(timeline.position_at(QuantumOffset::ZERO), Some(position));
        assert!((timeline.beat_period(0, rate().as_f32()).unwrap() - expected).abs() < 0.0001);
    }
}

#[test]
fn limiter_aligns_dry_and_wet_and_preserves_the_stereo_peak_ratio() {
    use crate::{
        inserts::LimiterSettings,
        node::kernels::{self, InputBuffer, NodeIo, NodeState, PreparedNode},
        quantities::{Decibels, Milliseconds},
    };
    for mix in [NormalizedValue::ZERO, NormalizedValue::FULL] {
        let delay = PreparedNode::Limiter {
            settings: LimiterSettings {
                ceiling: Decibels::new(-6.0).unwrap(),
                look_ahead: Milliseconds::new(1.0).unwrap(),
                release: Milliseconds::new(100.0).unwrap(),
                mix,
            },
            rate: rate(),
            line: 48,
        };
        let mut state = NodeState::initial(&delay);
        let mut history = vec![0.0; kernels::history_frames(&delay) * 2];
        let mut dry = [0.0; 128];
        dry[0] = 2.0;
        dry[1] = -0.5;
        let mut wet = [0.0; 128];
        let mut inputs = [InputBuffer::Unpatched; kernels::MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&dry);
        kernels::LIMITER.run(
            &delay,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: Default::default(),
                out: &mut wet,
                channels: ChannelLayout::Stereo,
                inputs,
                timeline: crate::time::QuantumTimeline::linear(Some(PlanPosition::ZERO)),
                controls: &[],
                slots: &[],
                history: &mut history,
                table: &[],
                samples: &[],
                sampler_maps: Default::default(),
                scripts: Default::default(),
            },
        );
        assert!(wet[..96].iter().chain(&wet[98..]).all(|&x| x == 0.0));
        let expected = if mix == NormalizedValue::FULL {
            10.0_f32.powf(-6.0 / 20.0)
        } else {
            2.0
        };
        assert!((wet[96] - expected).abs() < 1e-6);
        assert_eq!(wet[97], -0.25 * wet[96]);
    }
}

fn render_insert(
    kind: IrNodeKind,
    kernel: crate::node::kernels::Kernel,
    input: &[f32],
) -> Vec<f32> {
    use crate::node::kernels::{self, InputBuffer, NodeIo, NodeState};
    let plan = compile(
        &through(kind, ExecutionScope::Global),
        &RenderConfig::new(profile()),
    )
    .into_plan()
    .unwrap();
    let step = plan
        .prepared_nodes()
        .iter()
        .find(|node| {
            matches!(
                node,
                kernels::PreparedNode::ShimmerReverb { .. }
                    | kernels::PreparedNode::Chorus { .. }
                    | kernels::PreparedNode::Reverb { .. }
                    | kernels::PreparedNode::Limiter { .. }
            )
        })
        .unwrap();
    let mut state = NodeState::initial(step);
    let mut history = vec![0.0; kernels::history_frames(step) * 2];
    let mut output = vec![0.0; input.len()];
    for (dry, wet) in input.chunks(128).zip(output.chunks_mut(128)) {
        let mut inputs = [InputBuffer::Unpatched; kernels::MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(dry);
        kernel.run(
            step,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: Default::default(),
                out: wet,
                inputs,
                channels: ChannelLayout::Stereo,
                timeline: crate::time::QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                history: &mut history,
                table: &[],
                samples: &[],
                sampler_maps: Default::default(),
                scripts: Default::default(),
            },
        );
    }
    output
}

#[test]
fn shimmer_impulse_decays_even_at_maximum_feedback() {
    use crate::{
        inserts::ShimmerReverbSettings,
        node::kernels,
        quantities::{Seconds, Semitones},
    };
    let mut input = vec![0.0; 2 * 48_000 * 8];
    input[..2].fill(0.1);
    for (decay, shimmer) in [(0.7, 0.35), (1.0, 0.0), (1.0, 1.0)] {
        let kind = IrNodeKind::ShimmerReverb {
            settings: ShimmerReverbSettings {
                room_size: NormalizedValue::new(0.6).unwrap(),
                decay: NormalizedValue::new(decay).unwrap(),
                damping: NormalizedValue::new(0.4).unwrap(),
                pre_delay: Seconds::new(0.0).unwrap(),
                pitch: Semitones::new(12.0).unwrap(),
                shimmer: NormalizedValue::new(shimmer).unwrap(),
                mix: NormalizedValue::FULL,
            },
        };
        let wet = render_insert(kind, kernels::SHIMMER_REVERB, &input);
        let energy = |samples: &[f32]| samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
        let early = energy(&wet[..96_000]);
        let late = energy(&wet[wet.len() - 96_000..]);
        assert!(wet.iter().all(|v| v.is_finite()));
        assert!(
            early > 1e-8 && late < early * 1e-4,
            "decay {decay}, shimmer {shimmer}, first/last second energy {early} / {late}"
        );
    }
}

#[test]
fn reverb_pre_delay_translates_its_impulse_and_chorus_keeps_taps_on_the_input_side() {
    use crate::{
        inserts::{ChorusSettings, NodeVoiceCount, ReverbSettings},
        node::kernels,
        quantities::{Hertz, Seconds},
    };
    let mut input = vec![0.0; 16384];
    input[0] = 1.0;
    let room = |pre| {
        render_insert(
            IrNodeKind::Reverb {
                settings: ReverbSettings {
                    room_size: NormalizedValue::ZERO,
                    pre_delay: Seconds::new(pre).unwrap(),
                    damping: NormalizedValue::ZERO,
                    width: NormalizedValue::FULL,
                    mix: NormalizedValue::FULL,
                    decay: NormalizedValue::new(0.5).unwrap(),
                    diffusion: NormalizedValue::FULL,
                    low_cut: Hertz::new(80.0).unwrap(),
                },
            },
            kernels::REVERB,
            &input,
        )
    };
    let first = room(0.0);
    let delayed = room(0.01);
    assert!(delayed[..960].iter().all(|&x| x == 0.0));
    assert_eq!(&first[..first.len() - 960], &delayed[960..]);
    assert!(
        first
            .as_chunks::<2>()
            .0
            .iter()
            .any(|pair| pair[1].abs() > 1e-5)
    );
    let wet = render_insert(
        IrNodeKind::Chorus {
            settings: ChorusSettings {
                rate: Hertz::new(0.0).unwrap(),
                depth: NormalizedValue::ZERO,
                mix: NormalizedValue::FULL,
                voices: NodeVoiceCount::DUAL,
            },
        },
        kernels::CHORUS,
        &input,
    );
    let frames = wet.as_chunks::<2>().0;
    assert!(frames.iter().all(|pair| pair[1] == 0.0));
    for at in [528, 624] {
        assert!((frames[at][0] - 0.5).abs() < 0.001);
    }
}

#[test]
fn limiter_starts_its_attack_before_the_peak_and_releases_after_it() {
    use crate::{
        inserts::LimiterSettings,
        node::kernels,
        quantities::{Decibels, Milliseconds},
    };
    let mut input = vec![0.25; 32768];
    input[256] = 2.0;
    let wet = render_insert(
        IrNodeKind::Limiter {
            settings: LimiterSettings {
                ceiling: Decibels::new(-6.0).unwrap(),
                look_ahead: Milliseconds::new(1.0).unwrap(),
                release: Milliseconds::new(10.0).unwrap(),
                mix: NormalizedValue::FULL,
            },
        },
        kernels::LIMITER,
        &input,
    );
    let frames = wet.as_chunks::<2>().0;
    assert_eq!(frames[127][0], 0.25);
    for frame in 129..175 {
        assert!(frames[frame][0] < frames[frame - 1][0]);
    }
    assert!(frames[176][0] <= 0.5012 && frames[176][0] > 0.49);
    assert!(frames[225][0] < frames[1000][0] && (frames[8000][0] - 0.25).abs() < 1e-5);
}

#[test]
fn limiter_holds_across_consecutive_equal_and_smaller_peaks_without_gain_slam() {
    use crate::{
        inserts::LimiterSettings,
        node::kernels,
        quantities::{Decibels, Milliseconds},
    };
    let settings = LimiterSettings {
        ceiling: Decibels::new(-6.020_6).unwrap(),   // ~0.5
        look_ahead: Milliseconds::new(1.0).unwrap(), // 48 frames @ 48 kHz
        release: Milliseconds::new(2.0).unwrap(),
        mix: NormalizedValue::FULL,
    };
    let ceiling = crate::dsp_math::db_to_linear_f32(settings.ceiling.as_f32());

    // Back-to-back equal peaks at frames 0 and 48 (spaced by one look-ahead window) on a 0.1
    // floor: the second peak enters as the first exits, so gain stays held at ~0.25 through
    // frame 96 without releasing and slamming.
    let mut back_to_back = vec![0.1_f32; 512 * 2];
    back_to_back[0] = 2.0;
    back_to_back[1] = 2.0;
    back_to_back[48 * 2] = 2.0;
    back_to_back[48 * 2 + 1] = 2.0;
    let out = render_insert(
        IrNodeKind::Limiter { settings },
        kernels::LIMITER,
        &back_to_back,
    );
    let frames = out.as_chunks::<2>().0;
    assert!(
        frames.iter().all(|pair| pair[0].abs() <= ceiling + 1e-4),
        "no output frame may exceed ceiling"
    );
    let max_floor_between = (49..96).map(|f| frames[f][0]).fold(0.0_f32, f32::max);
    assert!(
        max_floor_between <= 0.026,
        "limiter released prematurely between adjacent look-ahead peaks: {max_floor_between}"
    );
    assert!(
        frames[400][0] > 0.09,
        "limiter must release after the second peak exits: {}",
        frames[400][0]
    );

    // Spaced equal peaks at frames 0 and 96 (gap of one look-ahead window): gain may begin
    // releasing after frame 48, then ramps smoothly back down before frame 144 without exceeding
    // ceiling.
    let mut spaced = vec![0.1_f32; 512 * 2];
    spaced[0] = 2.0;
    spaced[1] = 2.0;
    spaced[96 * 2] = 2.0;
    spaced[96 * 2 + 1] = 2.0;
    let out = render_insert(IrNodeKind::Limiter { settings }, kernels::LIMITER, &spaced);
    let frames = out.as_chunks::<2>().0;
    assert!(
        frames.iter().all(|pair| pair[0].abs() <= ceiling + 1e-4),
        "spaced peaks must not overshoot ceiling"
    );
    assert!(
        frames[400][0] > 0.09,
        "limiter must release after spaced peaks exit: {}",
        frames[400][0]
    );

    // Sliding-window expiry under sustained weaker input: 4.0 at frame 0 (target 0.125),
    // 2.0 at frame 20 (target 0.25), and sustained 1.0 thereafter (target 0.5). Once both
    // transient peaks exit the 48-frame look-ahead window (after frame 68), gain must recover
    // to ~0.5 rather than staying pinned at the expired 0.25 peak constraint.
    let mut sustained = vec![1.0_f32; 512 * 2];
    sustained[0] = 4.0;
    sustained[1] = 4.0;
    sustained[20 * 2] = 2.0;
    sustained[20 * 2 + 1] = 2.0;
    let out = render_insert(
        IrNodeKind::Limiter { settings },
        kernels::LIMITER,
        &sustained,
    );
    let frames = out.as_chunks::<2>().0;
    assert!(
        frames.iter().all(|pair| pair[0].abs() <= ceiling + 1e-4),
        "no output frame may exceed ceiling under chained descending peaks"
    );
    assert!(
        frames[68][0] <= ceiling + 1e-4,
        "second peak at frame 20 (delayed to frame 68) must be limited: {}",
        frames[68][0]
    );
    assert!(
        frames[400][0] > 0.45,
        "limiter must recover to ~0.5 once expired peaks leave the look-ahead window: {}",
        frames[400][0]
    );

    // Strictly decreasing signal above ceiling at maximum 100 ms look-ahead (4800 frames @ 48 kHz):
    // verifies bounded O(log L) max-tree expiry tracks every sliding-window peak accurately
    // without rescanning the delay line.
    let long_settings = LimiterSettings {
        ceiling: Decibels::new(-6.020_6).unwrap(),
        look_ahead: Milliseconds::new(100.0).unwrap(),
        release: Milliseconds::new(5.0).unwrap(),
        mix: NormalizedValue::FULL,
    };
    let mut ramp = vec![0.1_f32; 8192 * 2];
    for frame in 0..512 {
        let level = 4.0 - (frame as f32 / 512.0) * 3.0;
        ramp[frame * 2] = level;
        ramp[frame * 2 + 1] = level;
    }
    let out = render_insert(
        IrNodeKind::Limiter {
            settings: long_settings,
        },
        kernels::LIMITER,
        &ramp,
    );
    let frames = out.as_chunks::<2>().0;
    assert!(
        frames.iter().all(|pair| pair[0].abs() <= ceiling + 1e-4),
        "strictly decreasing ramp must stay within ceiling across 100 ms look-ahead"
    );
    assert!(
        frames[7000][0] > 0.09,
        "limiter must release smoothly after 100 ms look-ahead ramp exits: {}",
        frames[7000][0]
    );
}
