//! Global LFOs run on through a running reset.
use super::*;
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, LfoPolarity, LfoSeed, LfoWaveform, NodeId, PortId,
    SignalDomain,
};
use crate::quantities::{Amplitude, Hertz, NormalizedValue, PhaseOffset};

const RATE: f32 = 3.0;

/// A constant that an LFO multiplies. `first` numbers the nodes, the LFO last.
fn plan(first: u32, waveform: LfoWaveform, rate: f32) -> CompiledPlan {
    let [level, product, output, lfo] = [0, 1, 2, 3].map(|at| NodeId::new(first + at));
    let graph = GraphIr::builder()
        .node(
            level,
            IrNodeKind::Constant {
                level: Amplitude::UNITY,
            },
            ExecutionScope::Global,
        )
        .node(product, IrNodeKind::Amplifier, ExecutionScope::Global)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .node(
            lfo,
            IrNodeKind::Lfo {
                restart_on_assignment: false,
                waveform,
                rate: Hertz::new(rate).unwrap(),
                depth: NormalizedValue::FULL,
                phase_offset: PhaseOffset::ZERO,
                polarity: LfoPolarity::Bipolar,
                tempo_sync: None,
                seed: Some(LfoSeed::new(7)),
            },
            ExecutionScope::Global,
        )
        .connect(
            (level, PortId::FIRST),
            (product, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (lfo, PortId::FIRST),
            (product, PortId::new(1)),
            SignalDomain::Control,
        )
        .connect(
            (product, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    compile(&graph, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap()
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
        .prepare_running_replacement(next.into(), stream, request(None), |_| Some(at))
        .unwrap()
}

/// The sound from the start of the fade, after an edit that carries `pairs`.
fn edited(first: CompiledPlan, next: CompiledPlan, pairs: &[(NodeId, NodeId)]) -> Vec<f32> {
    let (mut control, mut audio) = start(first);
    let at = audio.clock();
    let mut packet = candidate(&mut control, next, at);
    control.carry_lfos(&mut packet, pairs).unwrap();
    let carry = usize::try_from(
        audio
            .frames_until_running_boundary(&packet)
            .unwrap()
            .as_u64(),
    );
    render(&mut audio, carry.unwrap());
    let mut begun = None;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        begun = Some(audio.begin_running_replacement(packet));
    });
    assert_eq!(allocations, 0);
    let mut packet = begun.unwrap().unwrap();
    let mut sound = vec![0.0; 64];
    let block = AudioBlockMut::new(&mut sound, 64, ChannelLayout::Mono).unwrap();
    audio
        .render_running_replacement(&mut packet, block)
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
fn a_carried_lfo_sounds_as_if_nothing_was_edited() {
    let pair = [(NodeId::new(4), NodeId::new(14))];
    // The random shapes also need the state of their generator.
    for (waveform, rate) in [
        (LfoWaveform::Sine, RATE),
        (LfoWaveform::SampleAndHold, 50.0),
        (LfoWaveform::SmoothRandom, 50.0),
    ] {
        let kept = undisturbed(plan(1, waveform, rate));
        // Other node ids stand for an edit that renumbered the plan.
        let edit = |pairs: &[_]| edited(plan(1, waveform, rate), plan(11, waveform, rate), pairs);
        let carried = edit(&pair);
        // The fade adds two equal signals, which can round.
        assert!(furthest(&carried[..64], &kept[..64]) < 1e-6);
        assert_eq!(carried[64..], kept[64..]);
        assert!(furthest(&edit(&[]), &kept) > 0.1);
    }
}

#[test]
fn a_new_rate_goes_on_from_the_phase_and_a_new_shape_starts_over() {
    let pair = [(NodeId::new(4), NodeId::new(14))];
    let sine = || plan(1, LfoWaveform::Sine, RATE);
    let kept = undisturbed(sine());
    let faster = edited(sine(), plan(11, LfoWaveform::Sine, RATE * 2.0), &pair);
    assert!((faster[64] - kept[64]).abs() < 0.01, "no jump");
    assert!(furthest(&faster, &kept) > 0.1, "the new rate is heard");
    let shape = |pairs: &[_]| edited(sine(), plan(11, LfoWaveform::Triangle, RATE), pairs);
    assert_eq!(shape(&pair), shape(&[]));
}

#[test]
fn only_a_waiting_reset_takes_known_lfos_once() {
    let (mut control, mut audio) = start(plan(1, LfoWaveform::Sine, RATE));
    let at = audio.clock();
    let mut packet = candidate(&mut control, plan(11, LfoWaveform::Sine, RATE), at);
    let [old, new, output] = [4, 14, 13].map(NodeId::new);
    for pairs in [
        &[(old, output)][..],
        &[(output, new)],
        &[(new, old)],
        &[(old, new), (old, new)],
    ] {
        assert!(matches!(
            control.carry_lfos(&mut packet, pairs),
            Err(PlanReplacementError::Lfo)
        ));
    }
    let (stranger, _audio) = start(plan(1, LfoWaveform::Sine, RATE));
    assert!(matches!(
        stranger.carry_lfos(&mut packet, &[(old, new)]),
        Err(PlanReplacementError::Credit)
    ));
    let many = vec![(old, new); 1 << 20];
    assert!(matches!(
        control.carry_lfos(&mut packet, &many),
        Err(PlanReplacementError::RunningBytes)
    ));
    let before = packet.transition_bytes().get();
    control.carry_lfos(&mut packet, &[(old, new)]).unwrap();
    let pair = size_of::<(crate::plan::NodeSlot, crate::plan::NodeSlot)>();
    assert_eq!(
        packet.transition_bytes().get() - before,
        u64::try_from(pair).unwrap()
    );
    let carry = usize::try_from(
        audio
            .frames_until_running_boundary(&packet)
            .unwrap()
            .as_u64(),
    );
    render(&mut audio, carry.unwrap());
    let mut packet = audio.begin_running_replacement(packet).unwrap();
    assert!(matches!(
        control.carry_lfos(&mut packet, &[(old, new)]),
        Err(PlanReplacementError::State)
    ));
}

#[test]
fn a_repeated_successor_is_refused_even_when_nothing_would_carry() {
    let (mut control, audio) = start(plan(1, LfoWaveform::Sine, RATE));
    let next = plan(11, LfoWaveform::Triangle, RATE);
    let mut packet = candidate(&mut control, next, audio.clock());
    let pair = (NodeId::new(4), NodeId::new(14));
    assert!(matches!(
        control.carry_lfos(&mut packet, &[pair, pair]),
        Err(PlanReplacementError::Lfo)
    ));
}

#[test]
fn a_refused_candidate_takes_no_lfos() {
    let (mut control, mut audio) = start(plan(1, LfoWaveform::Sine, RATE));
    let next = plan(11, LfoWaveform::Sine, RATE);
    let packet = candidate(&mut control, next, audio.clock());
    run(&mut audio, 4096);
    let mut late = audio.begin_running_replacement(packet).unwrap();
    assert!(matches!(
        late.outcome(),
        Some(PlanReplacementOutcome::Refused(_))
    ));
    assert!(matches!(
        control.carry_lfos(&mut late, &[(NodeId::new(4), NodeId::new(14))]),
        Err(PlanReplacementError::State)
    ));
}

#[test]
fn the_first_accepted_list_is_final_even_when_nothing_carries() {
    let (mut control, audio) = start(plan(1, LfoWaveform::Sine, RATE));
    let next = plan(11, LfoWaveform::Triangle, RATE);
    let mut packet = candidate(&mut control, next, audio.clock());
    let pair = [(NodeId::new(4), NodeId::new(14))];
    let before = packet.transition_bytes();
    control.carry_lfos(&mut packet, &pair).unwrap();
    assert_eq!(packet.transition_bytes(), before);
    assert!(matches!(
        control.carry_lfos(&mut packet, &pair),
        Err(PlanReplacementError::State)
    ));
}
