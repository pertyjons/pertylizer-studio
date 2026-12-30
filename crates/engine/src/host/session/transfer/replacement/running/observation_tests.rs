//! Taps follow the sound to a new plan, report it before the fade, and change nothing.
use super::*;
use crate::{
    compile::{RenderConfig, compile},
    host::session::transfer::replacement::PlanReplacementOutcome,
    ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain},
    observe::{
        ObservationSubscriptions, SubscriptionId, TelemetryConsumer, TelemetryHandle,
        TelemetryTransport,
    },
    plan::CompiledPlan,
    quantities::{Amplitude, ChannelLayout, SampleRate, TapCount},
    render::AudioBlockMut,
    tests::render_allocation::count_allocs,
};

const TAP: NodeId = NodeId::new(8);
const BUDGET: PreparedBytes = PreparedBytes::measured(4096);
const Q: usize = QUANTUM_FRAMES as usize;
const AFTER: usize = 1024;
fn profile(rate: f32) -> HostProfile {
    HostProfile::harness(
        SampleRate::new(rate).unwrap(),
        FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap()
}
fn limits() -> SessionTransferLimits {
    crate::host::session::transfer::tests::limits()
}
fn plan(profile: HostProfile, source: f32, trim: f32, extra: bool) -> CompiledPlan {
    let mut graph = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(source).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(4),
            IrNodeKind::Trim {
                level: Amplitude::new(trim).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(TAP, IrNodeKind::StereoMonitor, ExecutionScope::Global)
        .node(NodeId::new(9), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(4), PortId::FIRST),
            (TAP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (TAP, PortId::FIRST),
            (NodeId::new(9), PortId::FIRST),
            SignalDomain::Audio,
        );
    if extra {
        graph = graph.node(
            NodeId::new(2),
            IrNodeKind::StereoMonitor,
            ExecutionScope::Global,
        );
    }
    compile(&graph.build().unwrap(), &RenderConfig::new(profile))
        .into_plan()
        .unwrap()
}
fn start(plan: CompiledPlan, profile: HostProfile) -> (SessionControl, SessionAudio) {
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, profile, limits()).unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    (control, audio)
}
fn settle(control: &mut SessionControl, audio: &mut SessionAudio) {
    while let Some(command) = audio.take_completed() {
        let _receipt = control.collect(command).unwrap();
    }
}

/// A playing session with one tap read from this thread and one through telemetry.
struct Observed {
    control: SessionControl,
    audio: SessionAudio,
    store: ObservationSubscriptions,
    local: SubscriptionId,
    consumer: TelemetryConsumer,
    remote: TelemetryHandle,
    old: CompiledPlan,
    new: CompiledPlan,
}

impl Observed {
    /// Has rendered 256 frames, of which the last 192 came through the taps.
    fn playing() -> Self {
        let profile = profile(48_000.0);
        let old = plan(profile, 0.25, 1.0, false);
        let new = plan(profile, 1.0, 1.0, true);
        let tap = old.resolve_tap(TAP, PortId::FIRST).unwrap();
        let mut store = ObservationSubscriptions::prepare(&profile, &old).unwrap();
        let local = store.subscribe(&old, tap).unwrap();
        let (producer, mut consumer) =
            TelemetryTransport::prepare(&profile, &old, TapCount::measured(1)).unwrap();
        let remote = consumer.subscribe(&old, tap).unwrap();
        assert!(store.attach_telemetry(producer).is_none());
        let (mut control, mut audio) = start(old.clone(), profile);
        audio
            .render_observed(
                AudioBlockMut::new(&mut [0.0; 512], 256, ChannelLayout::Stereo).unwrap(),
                Some(&mut store),
            )
            .unwrap();
        settle(&mut control, &mut audio);
        Self {
            control,
            audio,
            store,
            local,
            consumer,
            remote,
            old,
            new,
        }
    }

    fn stage_telemetry(&mut self) {
        let telemetry = self.store.telemetry_mut().unwrap();
        let handoff = telemetry
            .prepare_handoff(&self.old, &self.new, BUDGET)
            .unwrap();
        assert!(telemetry.stage_handoff(handoff).is_none());
    }

    fn candidate(&mut self) -> Box<PreparedPlanReplacement> {
        let at = self.audio.clock();
        let stream = AdmittedCompiledStream::admit(&self.new, &[]).unwrap();
        let request = RunningReplacementRequest {
            profile: profile(48_000.0),
            transfer: limits(),
            maximum_timeline_events: EventCount::measured(16_384),
        };
        self.control
            .prepare_running_replacement(self.new.clone().into(), stream, request, |_| Some(at))
            .unwrap()
    }

    fn begin(
        &mut self,
        candidate: Box<PreparedPlanReplacement>,
        observe: bool,
    ) -> Box<PreparedPlanReplacement> {
        let mut begun = None;
        let allocations = count_allocs(|| {
            let observers = observe.then_some(&mut self.store);
            begun = Some(self.audio.begin_running_replacement(candidate, observers));
        });
        assert_eq!(allocations, 0);
        begun.unwrap().unwrap()
    }

    /// Renders the fade and what follows it, in blocks of `partition` frames.
    fn finish(
        &mut self,
        candidate: &mut PreparedPlanReplacement,
        partition: usize,
        observe: bool,
    ) -> Vec<f32> {
        let mut output = vec![0.0; AFTER * 2];
        for chunk in output.chunks_mut(partition * 2) {
            let allocations = count_allocs(|| {
                let frames = chunk.len() / 2;
                let block = AudioBlockMut::new(chunk, frames, ChannelLayout::Stereo).unwrap();
                let observers = observe.then_some(&mut self.store);
                if candidate.outcome().is_none() {
                    self.audio
                        .render_running_replacement(candidate, block, observers)
                        .unwrap();
                } else {
                    self.audio.render_observed(block, observers).unwrap();
                }
            });
            assert_eq!(allocations, 0);
        }
        output
    }
}

#[test]
fn telemetry_follows_the_new_plan_before_the_fade_without_changing_sound() {
    let mut silent = Observed::playing();
    let candidate = silent.candidate();
    let mut candidate = silent.begin(candidate, false);
    let expected = silent.finish(&mut candidate, 512, false);
    for partition in [1, 37, 64, 511] {
        let mut subject = Observed::playing();
        subject.stage_telemetry();
        let candidate = subject.candidate();
        let mut candidate = subject.begin(candidate, true);
        assert_eq!(subject.finish(&mut candidate, partition, true), expected);
        let mut tapped = vec![0.0; (AFTER + Q) * 2];
        let read = subject.consumer.read(subject.remote, &mut tapped).unwrap();
        assert_eq!((read.plan, read.ended), (subject.new.id(), false));
        assert_eq!(read.dropped, FrameCount::new(192));
        assert_eq!(read.frames.as_usize(), Some(AFTER));
        assert!(tapped[..AFTER * 2].iter().all(|sample| *sample == 1.0));
        assert!(subject.store.read(subject.local, &mut []).unwrap().ended);
        let receipt = subject.control.collect_replacement(candidate).unwrap();
        assert!(matches!(
            receipt.outcome,
            PlanReplacementOutcome::Installed(_)
        ));
    }
}

#[test]
fn telemetry_without_a_prepared_handoff_ends_and_the_sound_goes_on() {
    let mut subject = Observed::playing();
    let candidate = subject.candidate();
    let mut candidate = subject.begin(candidate, true);
    let output = subject.finish(&mut candidate, 64, true);
    assert!(output[Q * 2..].iter().all(|sample| *sample == 1.0));
    let mut tail = [0.0; 512];
    let read = subject.consumer.read(subject.remote, &mut tail).unwrap();
    assert_eq!((read.plan, read.ended), (subject.old.id(), true));
    assert!(tail[..192 * 2].iter().all(|sample| *sample == 0.25));
}

#[test]
fn a_refused_sound_leaves_the_taps_on_the_old_plan() {
    let mut subject = Observed::playing();
    subject.stage_telemetry();
    let late = subject.candidate();
    subject
        .audio
        .render_observed(
            AudioBlockMut::new(&mut [0.0; Q * 2], Q, ChannelLayout::Stereo).unwrap(),
            Some(&mut subject.store),
        )
        .unwrap();
    let late = subject.begin(late, true);
    assert!(matches!(
        late.outcome(),
        Some(PlanReplacementOutcome::Refused(_))
    ));
    assert_eq!(subject.store.plan(), subject.old.id());
    assert!(!subject.store.read(subject.local, &mut []).unwrap().ended);
    let read = subject.consumer.read(subject.remote, &mut []).unwrap();
    assert_eq!((read.plan, read.ended), (subject.old.id(), false));
}

#[test]
fn a_failed_or_interrupted_fade_ends_the_taps() {
    for fail in [false, true] {
        let mut subject = Observed::playing();
        subject.stage_telemetry();
        let candidate = subject.candidate();
        let mut candidate = subject.begin(candidate, true);
        let store = Some(&mut subject.store);
        if fail {
            let mut wrong_layout = [9.0; 1];
            let block = AudioBlockMut::new(&mut wrong_layout, 1, ChannelLayout::Mono).unwrap();
            assert!(
                subject
                    .audio
                    .render_running_replacement(&mut candidate, block, store)
                    .is_err()
            );
            assert_eq!(wrong_layout, [0.0]);
        } else {
            subject
                .audio
                .interrupt_running_reset_after_quiescence(&mut candidate, store)
                .unwrap();
        }
        let read = subject.consumer.read(subject.remote, &mut []).unwrap();
        assert_eq!((read.plan, read.ended), (subject.new.id(), true));
        let receipt = subject.control.collect_replacement(candidate).unwrap();
        assert!(matches!(
            receipt.outcome,
            PlanReplacementOutcome::Interrupted(_)
        ));
    }
}
