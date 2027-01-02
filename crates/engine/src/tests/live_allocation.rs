//! Phase 9A: live event delivery, and parameter updates allocate
//! nothing on the audio thread.
//!
//! Uses [`count_allocs`] from the render-loop allocation harness, which owns the process's
//! only counting allocator. Deallocation counts too, so no callback performs a final drop.
//! Only the operations a callback performs are counted; candidate preparation and
//! retirement collection are control-thread work and stay outside the counted regions.

use crate::compile::{RenderConfig, compile};
use crate::host::ConnectionGeneration;
use crate::host::live::{AuditionId, AuditionOutcome, LiveInputStream, UpdateVersion};
use crate::ingress::ReleaseCause;
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain,
};
use crate::midi_input::Midi1Input;
use crate::oversampling::InstrumentRate;
use crate::profile::HostProfile;
use crate::quantities::{
    Amplitude, ChannelLayout, EventCount, HeldNoteCount, NormalizedValue, ParameterValue,
    PreparedBytes, SampleRate, Seconds,
};
use crate::render::AudioBlockMut;
use crate::tests::render_allocation::count_allocs;
use crate::time::{FrameCount, QUANTUM_FRAMES};

const SOURCE: NodeId = NodeId::new(1);
const OUTPUT: NodeId = NodeId::new(2);
const ENVELOPE: NodeId = NodeId::new(11);
const AMPLIFIER: NodeId = NodeId::new(12);
const Q: usize = QUANTUM_FRAMES as usize;

fn profile() -> HostProfile {
    HostProfile::harness(
        SampleRate::new(48_000.0).expect("valid rate"),
        FrameCount::new(4_096),
        ChannelLayout::Mono,
    )
    .expect("valid harness profile")
}

/// A constant through a gated envelope, whose sustain is the live parameter.
fn gated_constant() -> GraphIr {
    rated_constant(InstrumentRate::Base)
}

fn sustain() -> crate::ir::ParameterId {
    crate::node::driven::parameter(crate::node::NodeKindId::Envelope, "sustain").unwrap()
}

fn rated_constant(rate: InstrumentRate) -> GraphIr {
    GraphIr::builder()
        .moves(ENVELOPE, sustain())
        .instrument_scope(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            rate,
        )
        .node(
            SOURCE,
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).expect("finite"),
            },
            ExecutionScope::Voice,
        )
        .node(
            ENVELOPE,
            IrNodeKind::Envelope {
                attack: Seconds::new(0.0).expect("not negative"),
                decay: Seconds::new(0.0).expect("not negative"),
                sustain: NormalizedValue::FULL,
                release: Seconds::new(0.0).expect("not negative"),
                velocity_sensitivity: NormalizedValue::FULL,
                shaping: crate::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (AMPLIFIER, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (ENVELOPE, PortId::FIRST),
            (AMPLIFIER, crate::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (AMPLIFIER, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: false,
                simultaneous_notes: HeldNoteCount::measured(4),
                simultaneous_holds: EventCount::measured(4),
            }],
            ..PlanDeclarations::default()
        })
        .build()
        .expect("a readable plan")
}

fn source() -> ConnectionGeneration {
    ConnectionGeneration::issue().expect("a fresh generation")
}

fn midi(bytes: [u8; 3]) -> Midi1Input {
    Midi1Input::from_bytes(bytes).expect("valid MIDI")
}

#[test]
fn live_ingress_delivery_and_parameter_updates_allocate_nothing() {
    let source = source();
    let plan = compile(&gated_constant(), &RenderConfig::new(profile()))
        .into_plan()
        .expect("an admitted plan");
    let slot = plan
        .resolve_parameter(ENVELOPE, sustain())
        .expect("a sustain slot");
    let note = plan.resolve_note(ENVELOPE).expect("a note target");
    let mut live = LiveInputStream::prepare(
        plan,
        profile(),
        note,
        &[source],
        EventCount::measured(8),
        PreparedBytes::measured(2_000_000),
    )
    .expect("a live stream");
    live.prepare_parameters(&[slot], PreparedBytes::measured(2_000_000))
        .expect("parameter cells");
    let mut pcm = [0.0; Q];
    let on = AuditionId::new(source, 1).expect("valid id");
    let off = AuditionId::new(source, 2).expect("valid id");

    let mut outcomes = [None; 2];
    let events = count_allocs(|| {
        let render = |live: &mut LiveInputStream, pcm: &mut [f32; Q]| {
            live.render(AudioBlockMut::new(pcm, Q, ChannelLayout::Mono).expect("valid block"))
                .expect("a rendered quantum");
        };
        render(&mut live, &mut pcm);
        live.queue(on, live.clock(), midi([0x90, 60, 127]))
            .expect("an admitted onset");
        for version in 1..=64 {
            live.update_parameter(
                slot,
                UpdateVersion::new(version).expect("valid version"),
                ParameterValue::new(0.5).expect("finite"),
            )
            .expect("an accepted update");
        }
        render(&mut live, &mut pcm);
        live.queue(off, live.clock(), midi([0x80, 60, 0]))
            .expect("an admitted release");
        render(&mut live, &mut pcm);
        live.render_automated(
            AudioBlockMut::new(&mut pcm, Q, ChannelLayout::Mono).expect("valid block"),
            None,
            &[(slot, ParameterValue::new(0.25).expect("finite"))],
        )
        .expect("loop automation");
        outcomes = [live.take_outcome(on), live.take_outcome(off)];
        live.end_at(live.clock(), ReleaseCause::Stop)
            .expect("an ordered stop");
        render(&mut live, &mut pcm);
    });
    assert_eq!(
        events, 0,
        "live delivery allocated or freed on the callback"
    );
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, Some(AuditionOutcome::Executed { .. })))
    );
}
