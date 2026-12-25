//! Live controller cells across arm and continuation: a seeded cell starts its source cold,
//! a change is resolved against the plan in force, and no cell crosses a continuation.
//!
//! The fixture's output level is a global amplifier driven by a live MIDI CC 74 source,
//! so the plan renders silence while that source rests at zero.
use super::*;
use crate::{
    controller::{ControllerKind, MidiCcNumber},
    host::mixed_targets::MixedControllerRoute,
    stream::{MixedControllerWrite, MixedTransferOutcome},
};

const CC: NodeId = NodeId::new(70);
const LEVEL: NodeId = NodeId::new(80);

fn cc74() -> MidiCcNumber {
    MidiCcNumber::new(74).expect("CC")
}

/// The voice program into a trim at `level` and the mono fold, then a global amplifier the
/// CC 74 source on `channel` (`None` omni) drives: its route `routed` or none, seeded with
/// `seed`.
fn targets(
    profile: HostProfile,
    level: f32,
    channel: Option<crate::quantities::MidiChannel>,
    routed: bool,
    seed: Option<f32>,
) -> MixedTargetAdmission {
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let graph = GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(317.0).unwrap(),
                amplitude: Amplitude::new(0.3).unwrap(),
            },
            voice,
        )
        .node(
            GATE,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            voice,
        )
        .node(AMP, IrNodeKind::Amplifier, voice)
        .node(
            TRIM,
            IrNodeKind::Trim {
                level: Amplitude::new(level).unwrap(),
            },
            global,
        )
        .node(
            CC,
            IrNodeKind::Controller {
                kind: ControllerKind::MidiCc(cc74()),
            },
            global,
        )
        .node(LEVEL, IrNodeKind::Amplifier, global)
        .node(FOLD, IrNodeKind::StereoToMono, global)
        .node(OUTPUT, IrNodeKind::Output, global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMP, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (GATE, PortId::FIRST),
            (AMP, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMP, PortId::FIRST),
            (TRIM, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (TRIM, PortId::FIRST),
            (FOLD, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (FOLD, PortId::FIRST),
            (LEVEL, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (CC, PortId::FIRST),
            (LEVEL, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (LEVEL, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
        )
        .declaring(PlanDeclarations {
            note_producers: vec![
                NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::NONE,
                },
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(2),
                    simultaneous_holds: EventCount::measured(2),
                },
            ],
            held_notes: HeldNoteCount::measured(4),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let plan = compile(&graph, &RenderConfig::new(profile))
        .into_plan()
        .unwrap();
    let slot = plan.resolve_note(GATE).unwrap();
    let events = [PlanEvent::new(
        PlanPosition::ZERO,
        CompiledPayload::NoteOn {
            slot,
            key: MidiNote::new(60).unwrap(),
            velocity: Velocity::FULL,
        },
    )];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let routes = if routed {
        let route = MixedControllerRoute::new(
            cc74(),
            channel,
            plan.resolve_controller(CC).expect("a controller"),
        );
        vec![match seed {
            Some(value) => route.seeded(NormalizedValue::new(value).unwrap()),
            None => route,
        }]
    } else {
        Vec::new()
    };
    MixedTargetAdmission::admit_with_controllers(plan, stream, slot, routes).unwrap()
}

fn arm(targets: MixedTargetAdmission, profile: HostProfile) -> Armed {
    let prepared = MixedJoinedStream::open(
        targets,
        StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
    )
    .unwrap()
    .prepare_initial()
    .unwrap();
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::ZERO)
        .unwrap();
    let suffix = prepared.prepare_suffix(history).unwrap();
    let candidate = prepared.stamp_suffix(suffix).unwrap();
    let capacity = MixedJoinedPrepared::transfer_capacity(&profile).get();
    prepared
        .arm_transfer_rehearsal(
            candidate,
            &profile,
            Ring::new(capacity),
            Ring::new(capacity),
        )
        .unwrap()
}

/// One measured callback and every result it produced.
fn render(armed: &mut Armed, frames: usize) -> (Vec<f32>, Vec<MixedTransferOutcome>) {
    let mut samples = vec![0.0; frames];
    assert_eq!(
        count_allocs(|| callback(&mut armed.audio, &mut armed.audio_port, &mut samples).unwrap()),
        0
    );
    let mut outcomes = Vec::new();
    while let Some(report) = armed.control.collect(&mut armed.control_port).unwrap() {
        outcomes.push(report.outcome());
    }
    (samples, outcomes)
}

fn change(armed: &mut Armed, value: f32) {
    let at = SampleTime::new(armed.audio.inner.audio.renderer.clock().as_u64() + 64);
    let origin = armed.control.origin();
    let write = MixedControllerWrite::received(
        cc74(),
        crate::quantities::MidiChannel::new(1).expect("valid channel"),
        NormalizedValue::new(value).unwrap(),
    );
    let (_id, request) = armed
        .control
        .inner
        .submit_controller_via(&mut armed.control_port, origin, at, write)
        .expect("minted");
    assert!(matches!(
        request,
        crate::stream::mixed::MixedIngressRequest::Controller { .. }
    ));
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
}

fn written(outcomes: &[MixedTransferOutcome]) -> Vec<u32> {
    outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            MixedTransferOutcome::Controller {
                result: Ok(applied),
                ..
            } => Some(applied.written().get()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_seeded_cell_starts_its_source_cold_and_a_change_is_resolved_on_audio() {
    let profile = profile(48_000.0);
    let channel = Some(crate::quantities::MidiChannel::new(1).expect("valid channel"));
    // Unseeded: the source rests at zero until a change reaches it.
    let mut armed = arm(targets(profile, 0.8, channel, true, None), profile);
    for _ in 0..8 {
        assert_eq!(
            peak(&render(&mut armed, 64).0),
            0.0,
            "the source rests at zero"
        );
    }
    change(&mut armed, 1.0);
    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.extend(render(&mut armed, 64).1);
    }
    assert_eq!(written(&outcomes), vec![1]);
    let loud = peak(&render(&mut armed, 256).0);
    assert!(loud > 0.05, "the change opened the level: {loud}");

    // Seeded: the very first callback already sounds at the seed, with no change sent.
    let mut seeded = arm(targets(profile, 0.8, channel, true, Some(1.0)), profile);
    let mut first = Vec::new();
    for _ in 0..12 {
        first.extend(render(&mut seeded, 64).0);
    }
    assert!(peak(&first) > 0.05, "the seed did not reach the source");
    change(&mut seeded, 0.0);
    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.extend(render(&mut seeded, 64).1);
    }
    assert_eq!(written(&outcomes), vec![1]);
    assert_eq!(
        peak(&render(&mut seeded, 256).0),
        0.0,
        "the later change was not applied"
    );

    // A cell the plan does not bind writes nothing, and the source keeps its value.
    let mut unbound = arm(targets(profile, 0.8, channel, false, None), profile);
    change(&mut unbound, 1.0);
    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.extend(render(&mut unbound, 64).1);
    }
    assert_eq!(written(&outcomes), vec![0]);
    assert_eq!(peak(&render(&mut unbound, 256).0), 0.0);
}

#[test]
fn a_plan_holding_a_live_controller_cell_never_continues() {
    let profile = profile(48_000.0);
    let channel = Some(crate::quantities::MidiChannel::new(1).expect("valid channel"));
    for (successor, why) in [
        (targets(profile, 0.8, channel, true, None), "the same cells"),
        (targets(profile, 0.4, channel, true, None), "a changed trim"),
        (
            targets(
                profile,
                0.4,
                Some(crate::quantities::MidiChannel::new(2).expect("valid channel")),
                true,
                None,
            ),
            "another channel",
        ),
        (targets(profile, 0.4, channel, false, None), "no cell"),
    ] {
        let mut armed = arm(targets(profile, 0.8, channel, true, None), profile);
        render(&mut armed, 64);
        let old = Arc::clone(&armed.control.inner.control.controllers);
        let plan = armed.audio.inner.audio.renderer.plan().id();
        let at = SampleTime::new(armed.audio.inner.audio.renderer.clock().as_u64() + 128);
        let refused = armed
            .control
            .prepare_continuation(successor, || Some(at), BYTES, RECORDS)
            .expect_err(why);
        assert!(
            matches!(
                refused.0,
                MixedContinuationPrepareError::Proof(ContinuationError::Plan)
            ),
            "{why}: {:?}",
            refused.0
        );
        assert!(refused.0.selects_reset(), "{why}");
        assert!(Arc::ptr_eq(&old, &armed.control.inner.control.controllers));
        assert!(Arc::ptr_eq(&old, &armed.audio.inner.audio.controllers));
        assert_eq!(armed.audio.inner.audio.renderer.plan().id(), plan);
    }
}
