//! Bound, private mixed history: scoped batches carry compiled-only spans.

use super::*;
use crate::compile::{RenderConfig, compile};
use crate::ir::{
    ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations, PortId,
    SignalDomain, parameters,
};
use crate::plan::{CompiledPlan, ControlRate, ParameterSlot};
use crate::profile::HostProfile;
use crate::quantities::{
    Amplitude, Cents, ChannelLayout, EventCount, Hertz, MidiNote, NormalizedValue, SampleRate,
    Seconds, Velocity,
};
use crate::render::{AudioBlockMut, NoteEdge, Renderer, TimedEvents};
use crate::sample::{
    PlayDirection, PlayMode, PlaybackRegion, PreparedSample, SampleFrame, SampleMap, SampleMapRef,
    SampleRef, SampleZone,
};
use crate::schedule::PlanEvent;
use crate::time::{FrameCount, TimeSource as TestOrigin};

mod arm;
#[cfg(feature = "simulated-ingress")]
pub(super) use arm::*;
mod audio;
mod collection;
#[cfg(feature = "simulated-ingress")]
mod ingress;
mod plans;
pub(super) use plans::*;
mod suffix;
mod timing;

const SOURCE: NodeId = NodeId::new(1);
const ENVELOPE: NodeId = NodeId::new(2);
const AMPLIFIER: NodeId = NodeId::new(3);
const OUTPUT: NodeId = NodeId::new(4);
const CONTROLLER: NodeId = NodeId::new(5);
const GLOBAL: NodeId = NodeId::new(6);
const NOTE_SOURCE: NodeId = NodeId::new(7);

impl MixedOneShotAudio {
    /// One test-only Live event through the owned arbiter, prepared before rendering.
    pub(super) fn arm_test_live_on(
        &mut self,
        at: SampleTime,
        key: MidiNote,
        velocity: Velocity,
    ) -> Result<NoteIdentity, MixedOneShotTestLiveError> {
        use MixedOneShotTestLiveError as Refused;
        #[cfg(feature = "simulated-ingress")]
        if self.test_ingress.adopted_by().is_some() {
            return Err(Refused::Timing);
        }
        if self.render_started
            || self.test_live.is_some()
            || at < self.audio.renderer.clock()
            || at >= self.timing.effective()
        {
            return Err(Refused::Timing);
        }
        if self.test_live_share < EventCount::measured(1) {
            return Err(Refused::Share);
        }
        let identity = self.audio.live_minter.mint_keyed(self.audio.note, key)?;
        self.test_live = Some(TimedEvent::new(
            crate::ingress::PerformanceIngress::envelope_for(
                self.audio.renderer.epoch(),
                at,
                crate::ingress::PerformanceIngress::simulated_source(),
            ),
            EventPayload::Note {
                identity,
                edge: NoteEdge::On {
                    slot: self.audio.note,
                    key,
                    velocity,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            },
        ));
        Ok(identity)
    }
}

pub(super) fn key(raw: u8) -> MidiNote {
    MidiNote::new(raw).expect("valid key")
}

fn restore(candidate: &MixedHistoryCandidate, slot: ParameterSlot) -> ScopedParameterRestore {
    candidate
        .restoration
        .iter()
        .find_map(|event| match event.payload() {
            EventPayload::ScopedRestore(restore) if restore.slot() == slot => Some(restore),
            _ => None,
        })
        .expect("one scoped event for the group")
}

fn render_quantum(renderer: &mut PreparedRenderer, events: &[TimedEvent]) -> Vec<f32> {
    let mut samples = vec![0.0_f32; crate::time::QUANTUM_FRAMES as usize];
    let frames = samples.len();
    let output = AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("mono block");
    renderer
        .render(output, TimedEvents::new(events))
        .expect("admitted quantum");
    samples
}

#[test]
fn private_audio_capsule_is_sendable_without_moving_control_or_source_history() {
    fn require_send<T: Send>() {}
    require_send::<MixedAudioCandidate>();

    for compiled_first in [true, false] {
        let prepared = bound_with_events(compiled_first, |note| {
            vec![PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            )]
        });
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(10))
            .expect("prefix");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let omitted = (
            suffix.omitted_release_count(),
            suffix.omitted_expression_count(),
        );
        let stamped = prepared.stamp_suffix(suffix).expect("private stamp");
        let event_count = stamped.event_count();
        let restoration_count = stamped.restoration_count();
        let outstanding_count = stamped.outstanding_count();
        let capsule = stamped.into_audio_capsule().expect("successor sequence");
        assert_eq!(capsule.plan, prepared.owner.control.plan.id());
        assert_eq!(capsule.epoch, prepared.epoch());
        assert_eq!(capsule.table, prepared.table_id());
        assert_eq!(
            capsule.anchor,
            StreamAnchor::new(SampleTime::new(64), PlanPosition::new(10))
        );
        assert_eq!(capsule.supersedes, ActivationSequence::INITIAL);
        assert_eq!(
            capsule.sequence,
            ActivationSequence::INITIAL.next().unwrap()
        );
        assert_eq!(capsule.event_count, event_count);
        assert_eq!(capsule.events.len(), event_count.as_usize().unwrap());
        assert_eq!(capsule.restoration_count, restoration_count);
        assert_eq!(capsule.outstanding_count, outstanding_count);
        assert_eq!(
            (capsule.omitted_releases, capsule.omitted_expressions),
            omitted
        );
        assert!(capsule.events.iter().all(|event| matches!(
            event.payload(),
            MixedCompiledPayload::Restore(_) | MixedCompiledPayload::On { .. }
        )));
        assert!(
            prepared.owner.audio.compiled_minter.untouched_for_test(),
            "boxing a tokenized candidate mints nothing"
        );
        drop(capsule);
    }
}

mod exact_tests;

#[test]
fn split_storage_failure_returns_the_same_mixed_target_binding_for_retry() {
    for compiled_first in [false, true] {
        let plan = mixed_plan_with_spans(
            compiled_first,
            HeldNoteCount::measured(2),
            HeldNoteCount::measured(3),
            EventCount::measured(3),
        );
        let note = plan.resolve_note(ENVELOPE).unwrap();
        let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
        let binding = MixedTargetAdmission::admit(plan, stream, note).unwrap();
        let plan_id = binding.plan().id();
        let spans = binding.spans();
        let anchor = StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO);
        // Two fresh-table arrays succeed, then the split's suffix reservation refuses.
        let refused =
            crate::identity::fail_storage_after(2, || MixedJoinedStream::open(binding, anchor))
                .unwrap_err();
        let (error, binding) = *refused;
        assert!(matches!(
            error,
            MixedStreamOpenError::Compile(CompileError::IdentityPartition(IdentityError::Storage(
                crate::identity::IdentityStorageError::Allocation("split identity slots")
            )))
        ));
        assert_eq!(binding.plan().id(), plan_id);
        assert_eq!(binding.spans(), spans);
        let joined = MixedJoinedStream::open(binding, anchor).unwrap();
        assert_eq!(joined.control().plan().id(), plan_id);
    }
}
