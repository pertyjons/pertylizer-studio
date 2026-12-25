//! What a kernel does, called directly.
//!
//! These are here rather than in `tests/` because a kernel's contract is stated in terms
//! the public API cannot express: a control signal has no path to the output node — the
//! output takes audio — so an envelope's shape is only observable through the node that
//! consumes it. Checking the kernel itself is the alternative to waiting for the rest of
//! the path, and it is a sharper instrument in any case: a rendered chain would hide a
//! wrong segment behind the amplifier that reads it.
//!
//! `tests/render_loop_purity.rs` scans `src/node/kernels.rs` and would fail on the
//! assertions themselves, which is the other reason these live in their own file.

use crate::node::kernels::{
    InputBuffer, MAX_INPUTS, NodeIo, NodeState, PreparedNode, Segment, TimedControl, envelope,
};
use crate::quantities::{NormalizedValue, ParameterValue, SegmentFrames};
use crate::time::QuantumOffset;

/// Run a kernel over one quantum-sized buffer and return what it wrote.
fn run(
    kernel: fn(&PreparedNode, &mut NodeState, &mut NodeIo<'_>),
    prepared: &PreparedNode,
    state: &mut NodeState,
    frames: usize,
) -> Vec<f32> {
    run_with(kernel, prepared, state, frames, &[])
}

/// The same, with sample-positioned control changes due inside the buffer.
fn run_with(
    kernel: fn(&PreparedNode, &mut NodeState, &mut NodeIo<'_>),
    prepared: &PreparedNode,
    state: &mut NodeState,
    frames: usize,
    controls: &[TimedControl],
) -> Vec<f32> {
    let mut out = vec![0.0; frames];
    // One quantum of the prepared amplitude, which is what an unsmoothed slot fills: the
    // kernel reads its quantum-rate control per frame from here (`SOUND-INV-024`).
    let ramps = [amplitude_of(prepared); crate::time::QUANTUM_FRAMES as usize];
    let mut io = NodeIo {
        assignments: Default::default(),
        auxiliary: [None, None, None],
        sampler_maps: Default::default(),
        out: &mut out,
        channels: crate::quantities::ChannelLayout::Mono,
        inputs: [InputBuffer::Unpatched; MAX_INPUTS],
        timeline: crate::time::QuantumTimeline::linear(None),
        controls,
        ramps: &ramps,
        samples: &[],
        scripts: crate::script::ScriptResources::default(),
        history: &mut [],
    };
    kernel(prepared, state, &mut io);
    out
}

/// The amplitude a prepared oscillator was authored with, or unity where the kind has none.
fn amplitude_of(prepared: &PreparedNode) -> f32 {
    match prepared {
        PreparedNode::Sine { amplitude, .. } | PreparedNode::Saw { amplitude, .. } => {
            amplitude.as_f32()
        }
        _ => 1.0,
    }
}

/// The rate the envelope fixtures convert their segment frames at.
const RATE: f64 = 48_000.0;

#[test]
fn impulse_visits_every_mapped_frame_including_multiple_turns_inside_a_quantum() {
    use crate::time::{PlanPosition, QuantumTimeline};

    for length in [1_u64, 2, 63, 64, 65, 127] {
        for phase in [0, length - 1] {
            let positions =
                std::array::from_fn(|frame| PlanPosition::new((phase + frame as u64) % length));
            for target in [0, length - 1] {
                let prepared = PreparedNode::Impulse {
                    position: PlanPosition::new(target),
                };
                let mut state = NodeState::initial(&prepared);
                let mut out = [9.0_f32; 64];
                let allocator_events = crate::tests::render_allocation::count_allocs(|| {
                    crate::node::kernels::impulse(
                        &prepared,
                        &mut state,
                        &mut NodeIo {
                            assignments: Default::default(),
                            auxiliary: [None, None, None],
                            sampler_maps: Default::default(),
                            out: &mut out,
                            channels: crate::quantities::ChannelLayout::Mono,
                            inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                            timeline: QuantumTimeline::mapped(&positions),
                            controls: &[],
                            ramps: &[],
                            samples: &[],
                            scripts: crate::script::ScriptResources::default(),
                            history: &mut [],
                        },
                    );
                });
                assert_eq!(allocator_events, 0);
                let mut expected = [0.0_f32; 64];
                let first = if target >= phase {
                    target - phase
                } else {
                    length - phase + target
                };
                let mut frame = first;
                while frame < 64 {
                    expected[frame as usize] = 1.0;
                    frame += length;
                }
                assert_eq!(
                    out, expected,
                    "length={length}, phase={phase}, target={target}"
                );
            }
        }
    }
}

#[test]
fn impulse_is_silent_on_a_held_quantum_even_at_its_own_position() {
    use crate::time::{PlanPosition, QuantumTimeline};

    // The held position equal to the target, and one inside the linear reach of the
    // quantum, which a kernel reading only `position_at(0)` would place at frame 5.
    for held in [17_u64, 12] {
        let prepared = PreparedNode::Impulse {
            position: PlanPosition::new(17),
        };
        let mut state = NodeState::initial(&prepared);
        let mut out = [9.0_f32; 64];
        crate::node::kernels::impulse(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                sampler_maps: Default::default(),
                out: &mut out,
                channels: crate::quantities::ChannelLayout::Mono,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                timeline: QuantumTimeline::held(Some(PlanPosition::new(held))),
                controls: &[],
                ramps: &[],
                samples: &[],
                scripts: crate::script::ScriptResources::default(),
                history: &mut [],
            },
        );
        assert_eq!(out, [0.0_f32; 64], "held at {held}");
    }
}

/// `frames` frames at [`RATE`], as the seconds the prepared record now carries: the kernel
/// rounds the product back to exactly `frames`.
fn secs(frames: SegmentFrames) -> crate::quantities::Seconds {
    crate::quantities::Seconds::new(frames.get() as f32 / RATE as f32).expect("finite")
}
/// An envelope whose segments each last `frames` frames at the given sustain level.
fn adsr(frames: u32, sustain: f32) -> PreparedNode {
    PreparedNode::Envelope {
        attack: secs(SegmentFrames::new(frames)),
        decay: secs(SegmentFrames::new(frames)),
        release: secs(SegmentFrames::new(frames)),
        sustain: NormalizedValue::new(sustain).expect("a level within the range"),
        velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
        rate: RATE,
    }
}

/// A gate edge at an offset inside the quantum about to be rendered.
///
/// Since P02-T007 a gate is sample-positioned (ADR-0001 clause 14), so it reaches the
/// kernel with the buffer rather than being set on the state beforehand. An edge at
/// offset 0 is what the old boundary-applied gate was, and every test below that only
/// cares about *whether* the gate is held uses that offset.
fn gate_at(offset: u16, held: bool) -> TimedControl {
    TimedControl::parameter(
        QuantumOffset::new(offset).expect("an offset inside the quantum"),
        crate::node::kernels::ENVELOPE_GATE,
        ParameterValue::new(if held { 1.0 } else { 0.0 }).expect("finite"),
    )
}

#[test]
fn an_ungated_envelope_is_silent() {
    let prepared = adsr(64, 0.5);
    let mut state = NodeState::initial(&prepared);
    let rendered = run(envelope, &prepared, &mut state, 64);
    assert!(
        rendered.iter().all(|value| *value == 0.0),
        "an envelope nobody gated has produced something"
    );
}

#[test]
fn a_held_gate_rises_then_settles_at_the_sustain_level() {
    let prepared = adsr(64, 0.5);
    let mut state = NodeState::initial(&prepared);
    // A segment of `n` frames writes `n` values, starting at the level it inherited and
    // ending one step short of its target: the target itself is the first value of the
    // segment that follows. That is what makes a chain continuous, and it is why the peak
    // lands on frame 65 rather than 64.
    let attack = run_with(envelope, &prepared, &mut state, 65, &[gate_at(0, true)]);
    let peak = attack.last().copied().unwrap_or(0.0);
    assert!(
        (peak - 1.0).abs() < 1e-6,
        "a 64-frame attack arrives at full level on the frame after it, not {peak}"
    );
    assert!(
        attack.first().copied().unwrap_or(1.0) == 0.0,
        "and it starts from the level it had, which was silence"
    );
    assert!(
        attack.windows(2).all(|pair| pair[1] >= pair[0]),
        "the attack segment rises monotonically"
    );

    let decay = run(envelope, &prepared, &mut state, 64);
    let settled = decay.last().copied().unwrap_or(0.0);
    assert!(
        (settled - 0.5).abs() < 1e-6,
        "a 64-frame decay arrives at the sustain level, not {settled}"
    );

    // Held, so it stays there for as long as the caller renders.
    let sustain = run(envelope, &prepared, &mut state, 256);
    assert!(
        sustain.iter().all(|value| (*value - 0.5).abs() < 1e-6),
        "a held gate holds the sustain level"
    );
    assert!(
        matches!(
            state,
            NodeState::Envelope {
                segment: Segment::Sustain,
                level,
                ..
            } if (level - 0.5).abs() < 1e-6
        ),
        "a held gate ends in Sustain at the sustain level, not {state:?}"
    );
}

#[test]
fn a_released_gate_falls_to_silence_and_stops() {
    let prepared = adsr(64, 0.5);
    let mut state = NodeState::initial(&prepared);
    run_with(envelope, &prepared, &mut state, 128, &[gate_at(0, true)]);

    let release = run_with(envelope, &prepared, &mut state, 65, &[gate_at(0, false)]);
    let last = release.last().copied().unwrap_or(1.0);
    assert!(
        last == 0.0,
        "a 64-frame release from the sustain level reaches exactly zero, not {last}"
    );
    assert!(
        matches!(
            state,
            NodeState::Envelope {
                segment: Segment::Idle,
                level: 0.0,
                ..
            }
        ),
        "and it stops there rather than falling through zero, not {state:?}"
    );
}

#[test]
fn a_note_let_go_early_still_reaches_silence() {
    // The release increment cannot be prepared from the sustain level, and a sustain of
    // zero is where that shows: an envelope released during its attack would sit at
    // whatever level it had reached, falling by zero per sample, for as long as the
    // stream ran. It is a held note nobody played, and it would be inaudible in a mix
    // and obvious in isolation.
    let prepared = adsr(64, 0.0);
    let mut state = NodeState::initial(&prepared);
    // Let go a quarter of the way up the attack.
    run_with(envelope, &prepared, &mut state, 16, &[gate_at(0, true)]);

    let release = run_with(envelope, &prepared, &mut state, 65, &[gate_at(0, false)]);
    assert_eq!(
        release.last().copied(),
        Some(0.0),
        "a release that started at a quarter level has to arrive at silence"
    );
    assert!(
        matches!(
            state,
            NodeState::Envelope {
                segment: Segment::Idle,
                ..
            }
        ),
        "and the envelope has to be idle afterwards, not {state:?}"
    );
}

#[test]
fn a_gate_edge_on_a_quantum_boundary_continues_from_where_the_ramp_is() {
    // The state a quantum leaves behind is the level the **next** sample would have, not
    // the last one it wrote — the counter has already moved past that. A release
    // beginning exactly on a boundary therefore starts where the attack had got to, and
    // storing the previous sample instead would put a one-step jump in the signal at
    // every boundary a note happens to end on.
    let prepared = adsr(64, 0.5);
    let mut state = NodeState::initial(&prepared);
    let attack = run_with(envelope, &prepared, &mut state, 32, &[gate_at(0, true)]);
    let after_boundary = match state {
        NodeState::Envelope { level, .. } => level,
        other => panic!("an envelope's state is an envelope: {other:?}"),
    };

    let release = run_with(envelope, &prepared, &mut state, 32, &[gate_at(0, false)]);
    let first = release.first().copied().unwrap_or(0.0);
    assert!(
        (first - after_boundary).abs() < 1e-6,
        "the release starts at the boundary level {after_boundary}, not at {first}"
    );
    let last_attack = attack.last().copied().unwrap_or(0.0);
    assert!(
        first > last_attack,
        "and the boundary level is one step further along the ramp than the last sample \
         written ({first} against {last_attack})"
    );
}

#[test]
fn a_gate_re_asserted_does_not_restart_the_note() {
    // Automation that emits the same held gate every quantum is ordinary, and treating
    // each of them as a note-on would restart the attack forever: the envelope would
    // never reach its sustain level, and a long note would sound like a stuttering one.
    // Attack begins on the **edge**.
    let prepared = adsr(64, 0.5);
    let mut state = NodeState::initial(&prepared);
    run_with(envelope, &prepared, &mut state, 128, &[gate_at(0, true)]);
    let settled = state;

    // Two runs from the same settled state: one told the gate is high again, one told
    // nothing. A retrigger would make them differ, and comparing against a control is
    // what turns "it stayed at sustain" into a check a wrong envelope can fail — an
    // envelope that restarted its attack from full level would also sit near 0.5.
    let mut reasserted = settled;
    let held = run_with(
        envelope,
        &prepared,
        &mut reasserted,
        64,
        &[gate_at(0, true)],
    );
    let mut untouched = settled;
    let control = run(envelope, &prepared, &mut untouched, 64);

    assert_eq!(
        held, control,
        "re-asserting a gate that is already held changed what the envelope wrote"
    );
    assert_eq!(
        reasserted, untouched,
        "re-asserting a gate that is already held changed the envelope's state"
    );
    assert!(
        held.iter().all(|value| (*value - 0.5).abs() < 1e-6),
        "and it stays at the sustain level rather than climbing again"
    );
}

#[test]
fn an_authored_duration_is_the_duration_it_takes() {
    // The reason the level is derived from a frame counter rather than accumulated: a
    // rounded per-sample increment added up over a one-second attack arrives tens of
    // samples early or late, and the error grows with the duration. Here the segment ends
    // on the frame it was given, at any length.
    for frames in [1_u32, 7, 64, 1_000, 48_000] {
        let prepared = adsr(frames, 0.5);
        let mut state = NodeState::initial(&prepared);
        let rendered = run_with(
            envelope,
            &prepared,
            &mut state,
            frames as usize + 1,
            &[gate_at(0, true)],
        );
        let arrival = rendered.last().copied().unwrap_or(0.0);
        assert!(
            (arrival - 1.0).abs() < 1e-6,
            "a {frames}-frame attack arrives at {arrival} rather than at full level"
        );
        let before = rendered
            .get(rendered.len().saturating_sub(2))
            .copied()
            .unwrap_or(1.0);
        assert!(
            before < 1.0 || frames == 1,
            "and it has not arrived early: the frame before is already at {before}"
        );
    }
}

#[test]
fn a_zero_length_attack_is_instantaneous_rather_than_infinite() {
    // The division-by-zero case, which is also the ordinary way to ask for a click: a
    // segment shorter than a frame moves the whole distance in one sample.
    let prepared = PreparedNode::Envelope {
        attack: secs(SegmentFrames::NONE),
        decay: secs(SegmentFrames::new(2)),
        release: secs(SegmentFrames::new(2)),
        sustain: NormalizedValue::new(0.5).expect("a level within the range"),
        velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
        rate: RATE,
    };
    let mut state = NodeState::initial(&prepared);
    let rendered = run_with(envelope, &prepared, &mut state, 4, &[gate_at(0, true)]);
    assert!(
        (rendered.first().copied().unwrap_or(0.0) - 1.0).abs() < f32::EPSILON,
        "the first sample of an instant attack is already at full level"
    );
}

#[test]
fn a_control_index_the_record_does_not_have_reads_as_nothing() {
    // The constants in `authored_value` are matched as **patterns**, and a name that is not
    // a constant in scope would silently become a binding that matches everything — which
    // would make every parameter of a node read as its first control's value. This is what
    // that failure would look like from outside: an index the kind does not declare.
    let prepared = PreparedNode::Sine {
        seconds_per_frame: 1.0 / 48_000.0,
        frequency: crate::quantities::Hertz::new(440.0).expect("finite"),
        amplitude: crate::quantities::Amplitude::UNITY,
    };
    assert_eq!(
        crate::node::kernels::authored_value(&prepared, crate::node::kernels::ControlIndex::new(7)),
        None,
        "an index this kind does not declare read as a value"
    );
    assert_eq!(
        crate::node::kernels::authored_value(&prepared, crate::node::kernels::SINE_AMPLITUDE),
        Some(ParameterValue::new(1.0).expect("finite"))
    );
}

#[test]
fn a_gate_edge_inside_a_quantum_takes_effect_at_its_own_sample() {
    // ADR-0001 clause 14 at the kernel: an edge at offset `k` is applied before frame `k`
    // is written and after frame `k - 1` was. With instantaneous segments the envelope is
    // at the sustain level from frame `k` onward and at zero before it, so the boundary is
    // one sample wide and a gate applied to the whole quantum — the behaviour before this
    // task — puts it at frame 0 instead.
    const OFFSET: u16 = 37;
    let prepared = PreparedNode::Envelope {
        attack: secs(SegmentFrames::NONE),
        decay: secs(SegmentFrames::NONE),
        release: secs(SegmentFrames::NONE),
        sustain: NormalizedValue::new(0.5).expect("a level within the range"),
        velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
        rate: RATE,
    };
    let mut state = NodeState::initial(&prepared);
    let rendered = run_with(
        envelope,
        &prepared,
        &mut state,
        64,
        &[gate_at(OFFSET, true)],
    );

    for (frame, value) in rendered.iter().enumerate() {
        let expected = if frame < OFFSET as usize { 0.0 } else { 0.5 };
        assert!(
            (*value - expected).abs() < 1e-6,
            "frame {frame} of a gate at offset {OFFSET} is {value} rather than {expected}"
        );
    }
}

#[test]
fn two_edges_in_one_quantum_each_take_effect_at_their_own_sample() {
    // A note let go and retriggered inside 1.33 ms. Both edges are separate edges at
    // separate samples, so an implementation that keeps one pending edge per node loses
    // the first and one that collapses them onto a boundary loses both positions.
    const OFF: u16 = 20;
    const ON: u16 = 23;
    let prepared = PreparedNode::Envelope {
        attack: secs(SegmentFrames::NONE),
        decay: secs(SegmentFrames::NONE),
        release: secs(SegmentFrames::NONE),
        sustain: NormalizedValue::new(0.5).expect("a level within the range"),
        velocity_sensitivity: crate::quantities::NormalizedValue::FULL,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
        rate: RATE,
    };
    let mut state = NodeState::initial(&prepared);
    run_with(envelope, &prepared, &mut state, 64, &[gate_at(0, true)]);

    let rendered = run_with(
        envelope,
        &prepared,
        &mut state,
        64,
        &[gate_at(OFF, false), gate_at(ON, true)],
    );
    for (frame, value) in rendered.iter().enumerate() {
        let silent = (OFF as usize..ON as usize).contains(&frame);
        let expected = if silent { 0.0 } else { 0.5 };
        assert!(
            (*value - expected).abs() < 1e-6,
            "frame {frame} between edges at {OFF} and {ON} is {value} rather than {expected}"
        );
    }
}

/// The widening kernel, at **every** channel count its port admits.
///
/// ADR-0041 clause 12: an audio kernel is tested at every count its own ports admit, and
/// the compiler's copy is the one whose port follows the stream — so it is the one kernel
/// in this phase that has two counts to be right at. At one channel it is a plain copy;
/// at two it must write each source sample into both channels of a frame, which is
/// clause 8's duplication.
#[test]
fn the_widening_writes_every_channel_of_every_frame() {
    use crate::node::kernels::{InputBuffer, MAX_INPUTS, NodeIo, PreparedNode, copy};
    use crate::quantities::ChannelLayout;

    let frames = 4;
    let source: Vec<f32> = (0..frames).map(|frame| frame as f32 + 1.0).collect();

    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        let channels = layout.channels();
        // Seeded with a value no copy produces, so a sample the kernel fails to write is
        // visible rather than indistinguishable from silence — which is the defect a
        // widening that treats a `c * Q` region as mono produces.
        let mut out = vec![-1.0_f32; frames * channels];
        let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
        inputs[0] = InputBuffer::Patched(&source);
        let mut io = NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: Default::default(),
            out: &mut out,
            channels: layout,
            inputs,
            timeline: crate::time::QuantumTimeline::linear(None),
            controls: &[],
            ramps: &[],
            samples: &[],
            scripts: crate::script::ScriptResources::default(),
            history: &mut [],
        };
        copy(
            &PreparedNode::Copy,
            &mut crate::node::kernels::NodeState::Stateless,
            &mut io,
        );

        for (frame, expected) in source.iter().enumerate() {
            for channel in 0..channels {
                assert_eq!(
                    out.get(frame * channels + channel).copied(),
                    Some(*expected),
                    "at {layout:?}, frame {frame} channel {channel} must carry the source \
                     sample"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The band-limited sawtooth
// ---------------------------------------------------------------------------
//
// `SOUND-INV-013` requires a node kind to justify itself by executable checks of its own
// rather than by likeness to V1, so none of these compares against V1's oscillator. They
// check what a sawtooth *is*: a ramp that rises between wraps, carries no DC over a whole
// number of periods, scales with its amplitude, and — the one that motivates the kernel
// existing at all — puts less energy near Nyquist than the naive ramp it corrects.

/// A prepared sawtooth at `hz`, for a 48 kHz stream.
fn saw_at(hz: f32, peak: f32) -> PreparedNode {
    PreparedNode::Saw {
        seconds_per_frame: 1.0 / 48_000.0,
        frequency: crate::quantities::Hertz::new(hz).expect("finite"),
        amplitude: crate::quantities::Amplitude::new(peak).expect("finite"),
    }
}

/// The naive ramp the kernel corrects, for the same phase walk.
///
/// Written here rather than exposed by the kernel, because a kernel that could produce
/// either shape would be one taking a parameter that selects between laws — which
/// `SOUND-INV-013` forbids. This is the test's own reference, not a mode.
fn naive_saw(hz: f64, peak: f64, frames: usize) -> Vec<f32> {
    let increment = hz / 48_000.0;
    let mut phase = 0.0_f64;
    let mut out = Vec::with_capacity(frames);
    for _ in 0..frames {
        out.push((peak * (2.0 * phase - 1.0)) as f32);
        phase += increment;
        if !(0.0..1.0).contains(&phase) {
            phase -= phase.floor();
        }
    }
    out
}

/// The magnitude of one DFT bin, evaluated directly.
///
/// A first-difference sum was the earlier instrument and it was the wrong one: it is a
/// high-pass over the **whole** sampled spectrum, so it cannot separate a folded partial from
/// a legitimate harmonic, and any short edge smoother would reduce it. An independent review
/// said so. This measures one named frequency instead, which is what a claim about aliasing
/// needs.
///
/// `bin` is in cycles per window, so a window of `samples.len()` frames at 48 kHz puts
/// `f · len / 48000` at frequency `f`. Every frequency used below is an exact integer bin, so
/// there is no leakage to argue about.
fn bin_magnitude(samples: &[f32], bin: usize) -> f64 {
    let n = samples.len() as f64;
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (index, sample) in samples.iter().enumerate() {
        let angle = -std::f64::consts::TAU * bin as f64 * index as f64 / n;
        re += f64::from(*sample) * angle.cos();
        im += f64::from(*sample) * angle.sin();
    }
    (re * re + im * im).sqrt() / n
}

#[test]
fn a_sawtooth_rises_between_its_wraps() {
    let prepared = saw_at(1_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 96);

    // 1 kHz at 48 kHz is 48 frames per period, so a wrap falls every 48 samples. Between
    // them the ramp must be monotonically rising; the correction touches only the frames
    // straddling a wrap.
    let mut rising = 0;
    for pair in rendered.windows(2) {
        if pair[1] > pair[0] {
            rising += 1;
        }
    }
    assert!(
        rising >= 90,
        "a sawtooth rises everywhere but at its wraps; only {rising} of 95 steps rose"
    );
}

#[test]
fn a_sawtooth_carries_no_dc_over_whole_periods() {
    let prepared = saw_at(1_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    // Ten whole periods, exactly.
    let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 480);

    let mean: f64 = rendered.iter().map(|s| f64::from(*s)).sum::<f64>() / 480.0;
    assert!(
        mean.abs() < 1e-3,
        "a sawtooth over whole periods is DC-free; mean was {mean}"
    );
}

/// The claim the kernel exists for, measured at the bins the aliases actually land in.
///
/// A 5 kHz sawtooth at 48 kHz has legitimate harmonics at 5, 10, 15 and 20 kHz. Its fifth
/// harmonic is 25 kHz, past the 24 kHz Nyquist, and folds to 23 kHz; the sixth folds to
/// 18 kHz, the seventh to 13 kHz, the eighth to 8 kHz and the ninth to 3 kHz. None of those
/// five frequencies carries a legitimate partial, so energy there **is** aliasing and nothing
/// else. A 480-frame window puts all of them on exact bins.
#[test]
fn band_limiting_removes_energy_from_the_bins_the_aliases_fold_into() {
    let prepared = saw_at(5_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let limited = run(crate::node::kernels::saw, &prepared, &mut state, 480);
    let naive = naive_saw(5_000.0, 1.0, 480);

    // Hertz to bin, for a 480-frame window at 48 kHz: f / 100.
    for alias_hz in [23_000, 18_000, 13_000, 8_000, 3_000] {
        let bin = alias_hz / 100;
        let corrected = bin_magnitude(&limited, bin);
        let uncorrected = bin_magnitude(&naive, bin);
        assert!(
            corrected < uncorrected * 0.4,
            "the correction must remove most of the alias at {alias_hz} Hz: {corrected} \
             against {uncorrected}"
        );
    }

    // And it must leave the real harmonics alone, which is what stops the test being
    // satisfied by attenuation.
    // The fundamental survives almost untouched, which no uniform attenuator would allow.
    let fundamental = bin_magnitude(&limited, 50) / bin_magnitude(&naive, 50);
    assert!(
        fundamental > 0.9,
        "the correction is local to the discontinuity, so the fundamental keeps its level; \
         it kept {fundamental}"
    );

    // And the discriminator: at *comparable* frequencies an alias is suppressed far more
    // than a harmonic. A first-order correction does roll the upper harmonics off — measured,
    // the 20 kHz harmonic keeps 0.545 — but the 8 kHz alias keeps 0.036, an order of
    // magnitude less than the 10 kHz harmonic beside it. Attenuation alone cannot separate
    // two bins that close.
    let harmonic_10k = bin_magnitude(&limited, 100) / bin_magnitude(&naive, 100);
    let alias_8k = bin_magnitude(&limited, 80) / bin_magnitude(&naive, 80);
    assert!(
        alias_8k * 10.0 < harmonic_10k,
        "the 8 kHz alias must be suppressed far more than the 10 kHz harmonic: {alias_8k} \
         against {harmonic_10k}"
    );
}

/// At or above Nyquist a sawtooth has no partial below Nyquist, so it is silent.
///
/// Two earlier revisions got this wrong in different ways, and both are worth a test. The
/// first let the residual run outside its domain and produced `1.127` at unity amplitude. The
/// second emitted the naive ramp, which at a 48 kHz frequency never advances the phase and so
/// is constant `-1` — DC from a node whose contract says DC-free — and at 24 kHz alternates
/// `-1, 0`, biased by half the amplitude. Silence is neither.
#[test]
fn a_sawtooth_at_or_past_nyquist_is_silent() {
    for hz in [24_000.0, 30_000.0, 48_000.0, 100_800.0, 1_000_000.0] {
        let prepared = saw_at(hz, 1.0);
        let mut state = NodeState::initial(&prepared);
        let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 256);

        assert!(
            rendered.iter().all(|s| *s == 0.0),
            "a sawtooth at {hz} Hz has no partial below Nyquist, so it is silent"
        );
    }
}

/// Just below Nyquist it still sounds, so the silence is a boundary rather than a cliff that
/// swallows the audible range.
#[test]
fn a_sawtooth_just_below_nyquist_still_sounds() {
    let prepared = saw_at(23_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 256);

    assert!(
        rendered.iter().any(|s| *s != 0.0),
        "23 kHz is below the 24 kHz Nyquist and must still be rendered"
    );
    assert!(
        rendered.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
        "and it stays inside its stated amplitude"
    );
}

/// The phase keeps advancing while a sawtooth is silent, so automation back into range
/// resumes where it would have been rather than where it stopped.
#[test]
fn a_silent_sawtooth_still_advances_its_phase() {
    let prepared = saw_at(48_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let _ = run(crate::node::kernels::saw, &prepared, &mut state, 64);

    let NodeState::Saw { phase, .. } = state else {
        panic!("a prepared sawtooth starts in the sawtooth state");
    };
    assert!(
        phase.is_finite() && (0.0..1.0).contains(&phase),
        "the phase stays wrapped and finite while the output is silent; it was {phase}"
    );
}

/// And the correction is local: at a low frequency the two are nearly the same signal.
///
/// This is what stops the previous test passing for the wrong reason — a kernel that simply
/// attenuated everything would satisfy it and fail this.
#[test]
fn the_correction_is_local_to_the_wrap() {
    let prepared = saw_at(50.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let limited = run(crate::node::kernels::saw, &prepared, &mut state, 960);
    let naive = naive_saw(50.0, 1.0, 960);

    // 50 Hz at 48 kHz is 960 frames per period, so exactly one wrap falls in this window.
    // Away from it the two signals must agree to the sample.
    let differing = limited
        .iter()
        .zip(&naive)
        .filter(|(a, b)| (f64::from(**a) - f64::from(**b)).abs() > 1e-6)
        .count();
    assert!(
        differing <= 4,
        "the residual is two frames wide at one wrap, so at most a handful may differ; \
         {differing} did"
    );
}

#[test]
fn a_sawtooth_scales_with_its_amplitude() {
    let loud = saw_at(1_000.0, 1.0);
    let quiet = saw_at(1_000.0, 0.25);
    let mut loud_state = NodeState::initial(&loud);
    let mut quiet_state = NodeState::initial(&quiet);

    let loud = run(crate::node::kernels::saw, &loud, &mut loud_state, 192);
    let quiet = run(crate::node::kernels::saw, &quiet, &mut quiet_state, 192);
    for (l, q) in loud.iter().zip(&quiet) {
        assert!(
            (f64::from(*l) * 0.25 - f64::from(*q)).abs() < 1e-6,
            "a quarter amplitude is a quarter of every sample"
        );
    }
}

/// A zero frequency must not divide by zero in the residual.
#[test]
fn a_sawtooth_at_zero_frequency_is_finite_and_still() {
    let prepared = saw_at(0.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 64);

    assert!(
        rendered.iter().all(|s| s.is_finite()),
        "the residual guards its divisor, so a still phase is finite"
    );
    assert!(
        rendered.windows(2).all(|w| (w[1] - w[0]).abs() < 1e-6),
        "a frequency of zero does not advance the phase, so the output does not move"
    );
}

/// A negative frequency runs the phase backwards and stays bounded.
#[test]
fn a_sawtooth_at_a_negative_frequency_stays_bounded() {
    let prepared = saw_at(-1_000.0, 1.0);
    let mut state = NodeState::initial(&prepared);
    let rendered = run(crate::node::kernels::saw, &prepared, &mut state, 480);

    assert!(
        rendered.iter().all(|s| s.is_finite() && s.abs() <= 1.01),
        "the phase wraps in both directions, so it cannot walk out of range"
    );
}

#[test]
fn a_latency_reset_invalidates_history_without_clearing_the_line() {
    use crate::node::kernels::{ControlIndex, latency};
    let prepared = PreparedNode::Latency { frames: 1_000_000 };
    let mut state = NodeState::Latency {
        write: 500,
        valid: 1_000_000,
    };
    let mut history = vec![7.0; 1_000_000];
    let mut out = [1.0, 2.0];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::InPlace;
    let controls = [TimedControl::parameter(
        QuantumOffset::ZERO,
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        latency(
            &prepared,
            &mut state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                sampler_maps: Default::default(),
                out: &mut out,
                channels: crate::quantities::ChannelLayout::Mono,
                inputs,
                timeline: crate::time::QuantumTimeline::linear(None),
                controls: &controls,
                ramps: &[],
                history: &mut history,
                samples: &[],
                scripts: crate::script::ScriptResources::default(),
            },
        )
    });
    assert_eq!(allocations, 0, "a positioned reset allocates nothing");
    assert_eq!(out, [0.0, 0.0]);
    assert_eq!(history[..2], [1.0, 2.0]);
    assert!(
        history[2..].iter().all(|sample| *sample == 7.0),
        "reset must not traverse the line"
    );
    assert!(matches!(state, NodeState::Latency { write: 2, valid: 2 }));
}

#[test]
fn a_latency_keeps_stereo_order_in_place_and_resets_at_the_positioned_sample() {
    use crate::node::kernels::{ControlIndex, latency};
    let prepared = PreparedNode::Latency { frames: 2 };
    let mut state = NodeState::Latency { write: 0, valid: 2 };
    let mut history = [1.0, 2.0, 3.0, 4.0];
    let mut out = [11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0];
    let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
    inputs[0] = InputBuffer::InPlace;
    let controls = [TimedControl::parameter(
        QuantumOffset::new(1).expect("offset"),
        ControlIndex::RESET,
        ParameterValue::ZERO,
    )];
    latency(
        &prepared,
        &mut state,
        &mut NodeIo {
            assignments: Default::default(),
            auxiliary: [None, None, None],
            sampler_maps: Default::default(),
            out: &mut out,
            channels: crate::quantities::ChannelLayout::Stereo,
            inputs,
            timeline: crate::time::QuantumTimeline::linear(None),
            controls: &controls,
            ramps: &[],
            history: &mut history,
            samples: &[],
            scripts: crate::script::ScriptResources::default(),
        },
    );
    assert_eq!(out, [1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 13.0, 14.0]);
}

#[test]
fn voice_sum_fades_spend_one_step_per_frame_with_identical_channel_gain() {
    use crate::{
        node::kernels::{ControlIndex, accumulate, copy},
        quantities::ChannelLayout,
        time::{FrameCount, QuantumTimeline},
    };
    for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
        for accumulating in [false, true] {
            let channels = layout.channels();
            let prepared = PreparedNode::Copy;
            let mut state = NodeState::initial(&prepared);
            let mut source = vec![0.0; 64 * channels];
            for frame in 0..64 {
                for channel in 0..channels {
                    source[frame * channels + channel] =
                        2.0 * f32::from(u16::try_from(channel + 1).unwrap());
                }
            }
            let kernel = if accumulating { accumulate } else { copy };
            for quantum in 0..2 {
                let mut output = vec![if accumulating { 8.0 } else { 0.0 }; 64 * channels];
                let controls = [if quantum == 0 {
                    TimedControl::parameter(
                        QuantumOffset::new(62).unwrap(),
                        ControlIndex::FADE_OUT,
                        ParameterValue::from_frames(FrameCount::new(8)),
                    )
                } else {
                    TimedControl::parameter(
                        QuantumOffset::new(8).unwrap(),
                        ControlIndex::RESET,
                        ParameterValue::ZERO,
                    )
                }];
                let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
                inputs[0] = InputBuffer::Patched(&source);
                if accumulating {
                    inputs[1] = InputBuffer::InPlace;
                }
                assert_eq!(
                    crate::tests::render_allocation::count_allocs(|| kernel(
                        &prepared,
                        &mut state,
                        &mut NodeIo {
                            assignments: Default::default(),
                            auxiliary: [None, None, None],
                            sampler_maps: Default::default(),
                            out: &mut output,
                            channels: layout,
                            inputs,
                            timeline: QuantumTimeline::linear(None),
                            controls: &controls,
                            ramps: &[],
                            samples: &[],
                            scripts: crate::script::ScriptResources::default(),
                            history: &mut [],
                        }
                    )),
                    0
                );
                for frame in 0..64 {
                    // Independent eight-frame ramp, beginning at frame 62 and
                    // crossing the quantum, then held silent until reset at 72.
                    let elapsed = quantum * 64 + frame;
                    let gain = match elapsed {
                        0..=62 | 72.. => 1.0,
                        63..=69 => f32::from(u16::try_from(70 - elapsed).unwrap()) / 8.0,
                        _ => 0.0,
                    };
                    for channel in 0..channels {
                        let input = 2.0 * f32::from(u16::try_from(channel + 1).unwrap());
                        let expected = if accumulating { 8.0 } else { 0.0 } + input * gain;
                        assert_eq!(
                            output[frame * channels + channel].to_bits(),
                            expected.to_bits(),
                            "layout={layout:?}, accumulating={accumulating}, frame={elapsed}, channel={channel}"
                        );
                    }
                }
                if quantum == 0 {
                    assert!(matches!(
                        state,
                        NodeState::Sum {
                            fade_remaining: 6,
                            fade_total: 8
                        }
                    ));
                } else {
                    assert!(matches!(
                        state,
                        NodeState::Sum {
                            fade_remaining: 0,
                            fade_total: 0
                        }
                    ));
                }
            }
        }
    }
}

#[test]
fn engine_dsp_primitives_hash_and_choice_ids_hold_invariants() {
    use crate::dsp::{
        AllpassState, BufferIndex, FilterState, NoiseState, OnePoleSmooth, Phase, StereoBalance,
        StereoSample, easing_position,
    };
    use crate::hash::{RtRng, splitmix64, splitmix64_unit};
    use crate::inserts::{
        ConvolverDecay, FftSizeOption, ImpulseResponse, ReverseGateMode, ReverseGateTrigger,
        WaveshaperCurve,
    };
    use crate::quantities::{SampleRate, Seconds};
    use crate::voice::{
        ChaoticSystem, EasingCurve, GrainSource, GrainWindow, KineticLoopMode, MathAlgo,
        MechanicalNoiseType, SidClock, SidFrequencyRegister, SidModel, SidNoiseSeed,
        SidPulseWidthRegister, SidQuality, SidSequenceLength, SidSequenceRate, SidWaveformMask,
        SubOscWaveform, TuringScale, Waveform,
    };

    // ConvolverDecay boundary validation
    assert!(ConvolverDecay::new(0.1).is_ok());
    assert!(ConvolverDecay::new(1.0).is_ok());
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.099,
        1.001,
        -0.5,
    ] {
        assert!(
            ConvolverDecay::new(bad).is_err(),
            "expected refusal for {bad}"
        );
    }

    // SidNoiseSeed and SID register boundary validation
    assert!(SidNoiseSeed::new(0).is_err());
    assert!(SidNoiseSeed::new(SidNoiseSeed::MAX + 1).is_err());
    assert_eq!(SidNoiseSeed::new(1).unwrap().as_u32(), 1);
    assert_eq!(
        SidNoiseSeed::new(SidNoiseSeed::MAX).unwrap().as_u32(),
        SidNoiseSeed::MAX
    );
    assert!(SidFrequencyRegister::try_from(65536).is_err());
    assert!(SidPulseWidthRegister::try_from(4096).is_err());
    assert!(SidSequenceLength::try_from(17).is_err());
    assert!(SidSequenceRate::try_from(0).is_err());
    assert!(SidSequenceRate::try_from(17).is_err());
    assert!(SidWaveformMask::try_from(16).is_err());

    // Hash and RtRng determinism and range
    for seed in [0_u64, 1, 42, 1_000_000, u64::MAX] {
        let u = splitmix64_unit(seed);
        assert!((0.0..1.0).contains(&u), "seed {seed} -> {u}");
        assert_eq!(u, splitmix64_unit(seed));
    }
    assert_ne!(splitmix64(1), splitmix64(2));
    let mut r1 = RtRng::new(42);
    let mut r2 = RtRng::new(42);
    assert_eq!(r1.next_bipolar().to_bits(), r2.next_bipolar().to_bits());
    assert_eq!(r1.next_bipolar().to_bits(), r2.next_bipolar().to_bits());

    // DSP primitive sanity checks
    let mut noise = NoiseState::new(0);
    let s = noise.next_bipolar();
    assert!((-1.0..=1.0).contains(&s));
    let mut ap = AllpassState::ZERO;
    assert_eq!(ap.process(1.0, 0.5), 0.5);
    let mut flt = FilterState::ZERO;
    assert!((flt.one_pole(1.0, 0.5) - 0.5).abs() < 1e-6);
    let buf = [0.0_f32, 1.0, 2.0, 3.0];
    let idx = BufferIndex::ZERO.advance(buf.len());
    assert_eq!(idx.as_usize(), 1);
    assert_eq!(idx.delay_read(1, buf.len()).as_usize(), 0);
    assert!((idx.read_interpolated(&buf, 0.5) - 0.5).abs() < 1e-6);
    assert!((idx.read_interpolated_newest(&buf, 0.0) - 0.0).abs() < 1e-6);
    let p = Phase::ZERO.advance(0.25);
    assert!((p.triangle() - 0.0).abs() < 1e-6);
    assert!((p.sawtooth() - (-0.5)).abs() < 1e-6);
    let panned = StereoSample::from_mono(1.0).apply_pan(StereoBalance::CENTER);
    assert!((panned.left - panned.right).abs() < 1e-6);
    let mut sm = OnePoleSmooth::new(Seconds::new(0.005).unwrap(), SampleRate::DVD_QUALITY);
    sm.set(0.25);
    assert!(sm.process(1.0) > 0.25);
    for curve in EasingCurve::ALL {
        assert!(easing_position(curve, 0.0, 0.5).is_finite());
        assert!((easing_position(curve, 1.0, 0.5) - 1.0).abs() < 1e-5);
    }

    // Choice key parity spot checks (exact V1 choice IDs, including `"bitwise"`)
    assert_eq!(MathAlgo::BitWise.id(), "bitwise");
    let assert_unique = |ids: &[&str]| {
        for (i, id) in ids.iter().enumerate() {
            assert!(!id.is_empty());
            assert!(!ids[..i].contains(id), "duplicate choice id {id}");
        }
    };
    assert_unique(&WaveshaperCurve::ALL.map(WaveshaperCurve::id));
    assert_unique(&ReverseGateMode::ALL.map(ReverseGateMode::id));
    assert_unique(&ReverseGateTrigger::ALL.map(ReverseGateTrigger::id));
    assert_unique(&FftSizeOption::ALL.map(FftSizeOption::id));
    assert_unique(&ImpulseResponse::ALL.map(ImpulseResponse::id));
    assert_unique(&SubOscWaveform::ALL.map(SubOscWaveform::id));
    assert_unique(&Waveform::ALL.map(Waveform::id));
    assert_unique(&MechanicalNoiseType::ALL.map(MechanicalNoiseType::id));
    assert_unique(&EasingCurve::ALL.map(EasingCurve::id));
    assert_unique(&KineticLoopMode::ALL.map(KineticLoopMode::id));
    assert_unique(&ChaoticSystem::ALL.map(ChaoticSystem::id));
    assert_unique(&MathAlgo::ALL.map(MathAlgo::id));
    assert_unique(&TuringScale::ALL.map(TuringScale::id));
    assert_unique(&GrainWindow::ALL.map(GrainWindow::id));
    assert_unique(&GrainSource::ALL.map(GrainSource::id));
    assert_unique(&SidModel::ALL.map(SidModel::id));
    assert_unique(&SidClock::ALL.map(SidClock::id));
    assert_unique(&SidQuality::ALL.map(SidQuality::id));
}
