//! Live control changes through the bridge: the causal order of the omni cell, each
//! change's own stamp, and credits an admitted owner can always grant.
//!
//! The fixture's output passes a global amplifier driven by the omni cell of CC 74, so the
//! rendered level is that cell's value; a second CC 74 source holds channel 1's cell.
use super::*;
use crate::{
    compile::{RenderConfig, compile},
    controller::{ControllerKind, MidiCcNumber},
    host::mixed_targets::{MixedControllerRoute, MixedTargetAdmission},
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    quantities::{Amplitude, HeldNoteCount, Hertz, MidiNote, NormalizedValue, Seconds, Velocity},
    stream::{MixedControllerWrite, MixedJoinedStream, MixedSourceController},
    time::StreamAnchor,
};

const SOURCE: NodeId = NodeId::new(10);
const GATE: NodeId = NodeId::new(20);
const AMP: NodeId = NodeId::new(30);
const TRIM: NodeId = NodeId::new(50);
const FOLD: NodeId = NodeId::new(55);
const LEVEL: NodeId = NodeId::new(58);
const OUTPUT: NodeId = NodeId::new(60);
const OMNI: NodeId = NodeId::new(70);
const CHANNEL: NodeId = NodeId::new(71);

fn cc74() -> MidiCcNumber {
    MidiCcNumber::new(74).expect("CC")
}

/// The voice program through a trim and the mono fold into the level amplifier the omni
/// CC 74 source drives; a channel-1 CC 74 source beside it. `routes` names the cells
/// bound: `None` omni, `Some(1)` channel 1. The live producer declares `holds` holds.
fn targets(profile: HostProfile, holds: u32, routes: &[Option<u8>]) -> MixedTargetAdmission {
    let voice = ExecutionScope::Voice;
    let global = ExecutionScope::Global;
    let controller = IrNodeKind::Controller {
        kind: ControllerKind::MidiCc(cc74()),
    };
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
                level: Amplitude::UNITY,
            },
            global,
        )
        .node(FOLD, IrNodeKind::StereoToMono, global)
        .node(LEVEL, IrNodeKind::Amplifier, global)
        .node(OMNI, controller, global)
        .node(CHANNEL, controller, global)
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
            (OMNI, PortId::FIRST),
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
                    simultaneous_notes: HeldNoteCount::measured(1),
                    simultaneous_holds: EventCount::NONE,
                },
                NoteProducerDeclaration {
                    compiled: false,
                    simultaneous_notes: HeldNoteCount::measured(holds),
                    simultaneous_holds: EventCount::measured(holds),
                },
            ],
            held_notes: HeldNoteCount::measured(holds + 1),
            ..crate::ir::PlanDeclarations::default()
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
            key: MidiNote::new(48).unwrap(),
            velocity: Velocity::FULL,
        },
    )];
    let stream = crate::schedule::AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let routes = routes
        .iter()
        .map(|channel| {
            let node = if channel.is_some() { CHANNEL } else { OMNI };
            MixedControllerRoute::new(
                cc74(),
                channel.map(|ch| MidiChannel::new(ch).expect("valid channel")),
                plan.resolve_controller(node).expect("a controller"),
            )
        })
        .collect();
    MixedTargetAdmission::admit_with_controllers(plan, stream, slot, routes).unwrap()
}

struct ControllerRig {
    armed: MixedBridgeArmed<Ring<MixedTransferCommand>, Ring<MixedTransferResult>>,
    first: Source,
    second: Source,
    rendered: Vec<f32>,
    reports: Vec<MixedBridgeReport>,
}

fn arm(
    profile: HostProfile,
    holds: u32,
    routes: &[Option<u8>],
) -> Result<ControllerRig, MixedTransferArmError> {
    let prepared = MixedJoinedStream::open(
        targets(profile, holds, routes),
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
    let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
    let first = Source::new("first");
    let second = Source::new("second");
    let armed = prepared
        .arm_bridge_rehearsal(
            candidate,
            &profile,
            MixedTransferSources::new(first.generation, second.generation).expect("sources"),
            MixedTransferFence {
                stage_cells: MixedTransferPlaces::new(8),
                held_onsets: MixedTransferPlaces::new(8),
                peer_wait: FrameCount::new(1 << 20),
            },
            Ring(HeapRb::new(depth + 1)),
            Ring(HeapRb::new(depth + 1)),
        )
        .map_err(|refusal| refusal.reason())?;
    let mut rig = ControllerRig {
        armed,
        first,
        second,
        rendered: Vec::new(),
        reports: Vec::new(),
    };
    let (packet, at) = rig.second.frontier(1 << 30);
    rig.armed
        .control
        .advance_frontier(packet, at)
        .expect("peer");
    Ok(rig)
}

impl ControllerRig {
    fn change(&mut self, at: u64, channel: u8, value: f32) -> (MixedSourcePacketId, MixedStaged) {
        let packet = self.first.packet();
        let staged = self
            .armed
            .control
            .stage_controller(MixedSourceController {
                packet,
                at: SampleTime::new(at),
                write: MixedControllerWrite::received(
                    cc74(),
                    MidiChannel::new(channel).expect("valid channel"),
                    NormalizedValue::new(value).unwrap(),
                ),
            })
            .expect("staged");
        (packet, staged)
    }

    fn note(&mut self, at: u64, bytes: [u8; 3]) -> MixedStaged {
        let handoff = self.first.handoff(at, bytes);
        self.armed.control.stage(handoff).expect("staged")
    }

    /// Pump every forwardable head, render one quantum and collect every result.
    fn step(&mut self) {
        loop {
            match self
                .armed
                .control
                .pump(&mut self.armed.control_port)
                .expect("pump")
            {
                MixedPumpStep::Idle(_) => break,
                MixedPumpStep::ControllerSplit { packet, split } => {
                    panic!("control change {packet:?} split: {split:?}")
                }
                _ => {}
            }
        }
        let mut samples = vec![0.0_f32; 64];
        let output = AudioBlockMut::new(&mut samples, 64, ChannelLayout::Mono).expect("block");
        self.armed
            .audio
            .render(&mut self.armed.audio_port, output)
            .expect("render");
        self.rendered.extend_from_slice(&samples);
        while let Some(report) = self
            .armed
            .control
            .collect(&mut self.armed.control_port)
            .expect("collect")
        {
            self.reports.push(report);
        }
    }

    fn run_to(&mut self, frames: usize) {
        while self.rendered.len() < frames {
            self.step();
        }
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

/// The omni cell takes every change of its controller number in arrival order. Channel 1
/// at 0.25, channel 2 at 0.5 and channel 1 again at full leave omni at full, as V1's
/// state and the host's retained state do: the third change may not join the first.
#[test]
fn interleaved_channels_keep_the_omni_cell_in_arrival_order() {
    let profile = history_tests::mixed_profile();
    let mut reference = arm(profile, 2, &[None]).expect("arms");
    assert_eq!(reference.change(256, 1, 1.0).1, MixedStaged::Staged);
    reference.run_to(2048);
    assert!(
        peak(&reference.rendered[1024..]) > 0.05,
        "the reference sounds"
    );

    let mut interleaved = arm(profile, 2, &[None]).expect("arms");
    let staged = [
        interleaved.change(256, 1, 0.25).1,
        interleaved.change(256, 2, 0.5).1,
        interleaved.change(256, 1, 1.0).1,
    ];
    interleaved.run_to(2048);
    // The rendered cell first: what the audio half applied, not the queue's shape.
    assert_eq!(
        bits(&interleaved.rendered[1024..]),
        bits(&reference.rendered[1024..]),
        "omni does not end at the last change"
    );
    assert_eq!(
        staged,
        [MixedStaged::Staged; 3],
        "a change joined an earlier writer of the omni cell"
    );

    // Uninterrupted, a same-stamp burst of one channel still takes one cell and settles
    // the superseded packet by the stage return.
    let mut burst = arm(profile, 2, &[None]).expect("arms");
    let (first, _) = burst.change(256, 1, 0.25);
    assert_eq!(
        burst.change(256, 1, 1.0).1,
        MixedStaged::Coalesced { superseded: first }
    );
    burst.run_to(2048);
    assert_eq!(
        bits(&burst.rendered[1024..]),
        bits(&reference.rendered[1024..])
    );
    let controllers = burst
        .reports
        .iter()
        .filter(|report| matches!(report.outcome(), MixedBridgeOutcome::Controller { .. }))
        .count();
    assert_eq!(controllers, 1, "one command for the coalesced burst");
}

/// A later change keeps its own stamp: the earlier value is heard until it.
#[test]
fn a_later_change_of_one_cell_is_applied_at_its_own_stamp() {
    let profile = history_tests::mixed_profile();
    let mut reference = arm(profile, 2, &[None]).expect("arms");
    assert_eq!(reference.change(256, 1, 1.0).1, MixedStaged::Staged);
    reference.run_to(4096);

    let mut later = arm(profile, 2, &[None]).expect("arms");
    let staged = [later.change(256, 1, 1.0).1, later.change(2048, 1, 0.0).1];
    later.run_to(4096);
    // The rendered cell first: what the audio half applied, not the queue's shape.
    assert_eq!(
        bits(&later.rendered[512..1984]),
        bits(&reference.rendered[512..1984]),
        "the earlier value was not heard until the later stamp"
    );
    assert_eq!(
        peak(&later.rendered[2176..]),
        0.0,
        "the later value was not applied"
    );
    assert_eq!(
        staged,
        [MixedStaged::Staged; 2],
        "a later change joined an earlier stamp"
    );
}

fn key_up_retired(reports: &[MixedBridgeReport]) -> bool {
    reports.iter().any(|report| {
        matches!(
            report.outcome(),
            MixedBridgeOutcome::KeyUp { result: Ok(_), .. }
        )
    })
}

fn written(reports: &[MixedBridgeReport]) -> Vec<u32> {
    reports
        .iter()
        .filter_map(|report| match report.outcome() {
            MixedBridgeOutcome::Controller {
                result: Ok(applied),
                ..
            } => Some(applied.written().get()),
            _ => None,
        })
        .collect()
}

/// The smallest admitted owner: one live hold over a three-entry store, whose withheld
/// budget is one credit. A change it can serve is served and the key-up behind it
/// retires within a bounded number of quanta; one its budget cannot cover is refused at
/// arm rather than left to wait forever.
#[test]
fn the_smallest_owner_serves_a_change_before_a_key_up_or_refuses_at_arm() {
    let profile = history_tests::profile_with_ingress_depth(EventCount::measured(3));
    // Each case runs to its bound before any is judged: a change one cell binds, and a
    // change no cell binds, which may not reserve a credit at all.
    let mut outcomes = Vec::new();
    for routes in [&[Some(1)][..], &[][..]] {
        let mut rig = arm(profile, 1, routes).expect("the owner arms");
        let staged = [
            rig.note(256, [0x90, 60, 100]),
            rig.change(256, 1, 0.5).1,
            rig.note(320, [0x80, 60, 0]),
        ];
        for _ in 0..64 {
            rig.step();
            if key_up_retired(&rig.reports) {
                break;
            }
        }
        outcomes.push((key_up_retired(&rig.reports), written(&rig.reports), staged));
    }
    assert_eq!(
        outcomes,
        vec![
            (true, vec![1], [MixedStaged::Staged; 3]),
            (true, vec![0], [MixedStaged::Staged; 3]),
        ],
        "a key-up behind a control change never retired, or the change wrote the wrong cells"
    );

    // Channel 1 and omni bound: one change needs two credits, the budget holds one.
    let refused = arm(profile, 1, &[Some(1), None])
        .err()
        .expect("an owner whose budget cannot cover one change is refused at arm");
    assert!(
        refused
            .to_string()
            .contains("budget 1 cannot cover a live control change of 2 bound cells"),
        "{refused}"
    );
}
