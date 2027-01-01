//! States outside the voices go on through a running reset.
use super::*;
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoSeed, LfoWaveform, NodeId, PortId,
    SignalDomain,
};
use crate::logical::{LogicalNodeIdentity, ProjectNamespace};
use crate::quantities::{Amplitude, Hertz, NormalizedValue, PhaseOffset};

const RATE: f32 = 3.0;

fn identity(ordinal: u64) -> LogicalNodeIdentity {
    LogicalNodeIdentity::new(ProjectNamespace::from_bytes([3; 16]), ordinal).unwrap()
}

fn compiled(graph: crate::ir::GraphIrBuilder) -> CompiledPlan {
    compile(&graph.build().unwrap(), &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
}

/// A level that an LFO multiplies. `first` numbers the nodes, and `owner` is the LFO in the
/// project.
fn wobble(first: u32, owner: u64, waveform: LfoWaveform, rate: f32, seed: u32) -> CompiledPlan {
    let [level, product, output, lfo] = [0, 1, 2, 3].map(|at| NodeId::new(first + at));
    let kind = IrNodeKind::Lfo {
        restart_on_assignment: false,
        waveform,
        rate: Hertz::new(rate).unwrap(),
        depth: NormalizedValue::FULL,
        phase_offset: PhaseOffset::ZERO,
        polarity: LfoPolarity::Bipolar,
        tempo_sync: None,
        seed: Some(LfoSeed::new(seed)),
    };
    let one = IrNodeKind::Constant {
        level: Amplitude::UNITY,
    };
    let (global, audio) = (ExecutionScope::Global, SignalDomain::Audio);
    compiled(
        GraphIr::builder()
            .node(level, one, global)
            .node(product, IrNodeKind::Amplifier, global)
            .node(output, IrNodeKind::Output, global)
            .logical_node(lfo, identity(owner), kind, global)
            .connect((level, PortId::FIRST), (product, PortId::FIRST), audio)
            .connect(
                (lfo, PortId::FIRST),
                (product, PortId::new(1)),
                SignalDomain::Control,
            )
            .connect((product, PortId::FIRST), (output, PortId::FIRST), audio),
    )
}

/// `level` through a delay line of `frames`, beside the same level without one. The compiler
/// aligns the other cable with a line of its own.
fn lines(first: u32, level: f32, frames: u64) -> CompiledPlan {
    let [source, late, sum, mono, output] = [0, 1, 2, 3, 4].map(|at| NodeId::new(first + at));
    let level = Amplitude::new(level).unwrap();
    let latency = IrNodeKind::Latency {
        frames: FrameCount::new(frames),
    };
    let (global, audio) = (ExecutionScope::Global, SignalDomain::Audio);
    let port = PortId::FIRST;
    compiled(
        GraphIr::builder()
            .logical_node(source, identity(1), IrNodeKind::Constant { level }, global)
            .logical_node(late, identity(2), latency, global)
            .logical_node(sum, identity(3), IrNodeKind::Mix, global)
            .node(mono, IrNodeKind::StereoToMono { side: None }, global)
            .node(output, IrNodeKind::Output, global)
            .connect((source, port), (late, port), audio)
            .connect((source, port), (sum, port), audio)
            .connect((late, port), (sum, port), audio)
            .connect((sum, port), (mono, port), audio)
            .connect((mono, port), (output, port), audio),
    )
}

/// Renders in callbacks the profile admits.
fn run(audio: &mut SessionAudio, frames: usize) -> Vec<f32> {
    let mut sound = Vec::new();
    while sound.len() < frames {
        sound.extend(render(audio, (frames - sound.len()).min(512)));
    }
    sound
}

fn start(plan: CompiledPlan) -> (SessionControl, SessionAudio) {
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, profile(), limits()).unwrap();
    audio
        .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    run(&mut audio, 4096);
    collect(&mut control, &mut audio);
    (control, audio)
}

fn candidate(
    control: &mut SessionControl,
    next: CompiledPlan,
    at: SampleTime,
) -> Box<PreparedPlanReplacement> {
    let stream = AdmittedCompiledStream::admit(&next, &[]).unwrap();
    control
        .prepare_running_replacement(next.into(), stream, request(), |_| Some(at))
        .unwrap()
}

/// The sound from the start of the fade.
fn edited(first: CompiledPlan, next: CompiledPlan) -> Vec<f32> {
    let (mut control, mut audio) = start(first);
    let at = audio.clock();
    let packet = candidate(&mut control, next, at);
    let carry = usize::try_from(
        audio
            .frames_until_running_boundary(&packet)
            .unwrap()
            .as_u64(),
    );
    render(&mut audio, carry.unwrap());
    let mut begun = None;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        begun = Some(audio.begin_running_replacement(packet, None));
    });
    assert_eq!(allocations, 0);
    let mut packet = begun.unwrap().unwrap();
    let mut sound = vec![0.0; 64];
    let block = AudioBlockMut::new(&mut sound, 64, ChannelLayout::Mono).unwrap();
    audio
        .render_running_replacement(&mut packet, block, None)
        .unwrap();
    let receipt = control.collect_replacement(packet).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    sound.extend(run(&mut audio, 4096));
    sound
}

fn undisturbed(first: CompiledPlan) -> Vec<f32> {
    let (_control, mut audio) = start(first);
    let carry = audio.renderer.carry_frames();
    render(&mut audio, carry);
    run(&mut audio, 64 + 4096)
}

fn furthest(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    (a.iter().zip(b)).fold(0.0, |most, (a, b)| most.max((a - b).abs()))
}

#[test]
fn an_lfo_that_both_plans_have_sounds_as_if_nothing_was_edited() {
    // The random shapes also need the state of their generator.
    for (waveform, rate) in [
        (LfoWaveform::Sine, RATE),
        (LfoWaveform::SampleAndHold, 50.0),
        (LfoWaveform::SmoothRandom, 50.0),
    ] {
        let first = || wobble(1, 9, waveform, rate, 7);
        let kept = undisturbed(first());
        // Other node ids stand for an edit that renumbered the plan.
        let same = edited(first(), wobble(11, 9, waveform, rate, 7));
        // The fade adds two equal signals, which can round.
        assert!(furthest(&same[..64], &kept[..64]) < 1e-6);
        assert_eq!(same[64..], kept[64..]);
        let other = edited(first(), wobble(1, 8, waveform, rate, 7));
        assert!(furthest(&other, &kept) > 0.1, "another LFO starts afresh");
    }
}

#[test]
fn a_new_rate_goes_on_from_the_phase_and_a_new_seed_starts_over() {
    let sine = || wobble(1, 9, LfoWaveform::Sine, RATE, 7);
    let kept = undisturbed(sine());
    let faster = edited(sine(), wobble(11, 9, LfoWaveform::Sine, RATE * 2.0, 7));
    assert!((faster[64] - kept[64]).abs() < 0.01, "no jump");
    assert!(furthest(&faster, &kept) > 0.1, "the new rate is heard");
    let random = |owner, seed| wobble(11, owner, LfoWaveform::SampleAndHold, 50.0, seed);
    assert_eq!(
        edited(random(9, 7), random(9, 6)),
        edited(random(9, 7), random(8, 6))
    );
}

#[test]
fn delay_lines_play_out_and_a_line_of_another_length_starts_empty() {
    let same = edited(lines(1, 1.0, 1000), lines(11, 0.0, 1000));
    // Both the authored line and the one that aligns the other cable are full.
    assert!(same[64..1000].iter().all(|sample| *sample == 2.0));
    assert!(same[1000..].iter().all(|sample| *sample == 0.0));
    let other = edited(lines(1, 1.0, 1000), lines(11, 0.0, 999));
    assert!(other[64..].iter().all(|sample| *sample == 0.0));
}
