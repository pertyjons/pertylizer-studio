//! Structural mixed continuation through the actual transfer owner, against an unedited
//! reference rig. The successor relocates voice nodes, voice parameter rows, restoration
//! groups and the voice note slot, so a numeric retag cannot reproduce the reference.
use super::*;
use crate::{
    plan::binding::ProspectiveBindings,
    stream::{MixedActivationKind, mixed::MixedCompiledPayload},
};

const RELOCATED: Shape = Shape {
    prefixes: 3,
    dormant_gate: true,
    ..Shape::BASE
};

fn arm_shape(profile: HostProfile, shape: Shape) -> Armed {
    let prepared = MixedJoinedStream::open(
        shaped_targets(profile, shape),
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

fn counters(armed: &Armed) -> (u64, u64) {
    let diagnostics = armed.audio.inner.audio.renderer.diagnostics();
    (
        diagnostics.foreign_slot_events(),
        diagnostics.orphan_note_events(),
    )
}

fn at_offset(armed: &Armed, frames: u64) -> SampleTime {
    SampleTime::new(armed.audio.inner.audio.renderer.clock().as_u64() + frames)
}

fn prepare_structural(
    armed: &mut Armed,
    profile: HostProfile,
    shape: Shape,
    at: SampleTime,
) -> Box<MixedContinuationPacket> {
    armed
        .control
        .prepare_structural_continuation(
            shaped_targets(profile, shape),
            || Some(at),
            BYTES,
            RECORDS,
        )
        .unwrap()
}

/// What the successor actually relocates. Each assertion is a numeric-retag falsifier.
fn assert_relocated(armed: &Armed, packet: &MixedContinuationPacket) {
    let structural = packet
        .proof
        .structural
        .as_ref()
        .expect("the structural law was used");
    assert!(
        structural
            .voice_nodes
            .iter()
            .any(|pair| pair.old.index() != pair.new.index()),
        "voice node storage relocates"
    );
    assert!(
        structural
            .voice_parameters
            .iter()
            .any(|pair| pair.old.index() != pair.new.index()),
        "voice parameter rows relocate"
    );
    let old = &armed.control.inner.control;
    assert_ne!(
        old.live_slot.index(),
        packet.live_slot.index(),
        "the voice note slot is logically reindexed"
    );
    let groups = |partition: &MixedInstancePartition| {
        partition
            .restoration_groups()
            .iter()
            .map(|group| group.parameter().index())
            .collect::<Vec<_>>()
    };
    assert!(!old.partition.restoration_groups().is_empty());
    assert_eq!(
        old.partition.restoration_groups().len(),
        packet.audio_partition.restoration_groups().len()
    );
    assert_ne!(
        groups(&old.partition),
        groups(&packet.audio_partition),
        "restoration groups are reindexed"
    );
}

fn collect_installed(armed: &mut Armed, plan: PlanId, boundary: SampleTime) {
    let packet = armed.audio.take_retired_continuation().unwrap();
    assert_eq!(
        packet.outcome(),
        Some(MixedContinuationOutcome::InstalledRendered { plan, boundary })
    );
    let retired = armed.control.collect_continuation(packet).unwrap();
    assert_eq!(
        retired.outcome(),
        Some(MixedContinuationOutcome::InstalledRendered { plan, boundary })
    );
    drop(retired);
    assert_eq!(armed.control.inner.control.plan.id(), plan);
    assert_eq!(armed.audio.inner.audio.renderer.plan().id(), plan);
    assert!(Arc::ptr_eq(
        &armed.control.inner.control.partition,
        &armed.audio.inner.audio.partition
    ));
    assert_eq!(
        armed.control.inner.control.live_slot,
        armed.audio.inner.audio.note
    );
    assert!(armed.control.continuation_pending.is_none());
}

/// [`advance`], also reporting whether the compared block was audible.
fn advance_sounding(armed: &mut Armed, reference: &mut Armed, frames: usize) -> bool {
    let mut samples = vec![0.0; frames];
    let mut expected = vec![0.0; frames];
    assert_eq!(
        count_allocs(|| callback(&mut armed.audio, &mut armed.audio_port, &mut samples).unwrap()),
        0
    );
    callback(
        &mut reference.audio,
        &mut reference.audio_port,
        &mut expected,
    )
    .unwrap();
    assert_eq!(samples, expected);
    while armed
        .control
        .collect(&mut armed.control_port)
        .unwrap()
        .is_some()
    {}
    while reference
        .control
        .collect(&mut reference.control_port)
        .unwrap()
        .is_some()
    {}
    samples.iter().any(|sample| *sample != 0.0)
}

fn key_up(armed: &mut Armed, at: SampleTime, handle: crate::stream::MixedKeyUpHandle) {
    let _up = armed
        .control
        .submit_key_up(&mut armed.control_port, MixedSourceKeyUp { at, handle })
        .unwrap();
}

#[test]
fn structural_continuation_keeps_held_and_future_live_notes_across_reindexing_at_four_rates() {
    for hz in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        let profile = profile(hz);
        let mut armed = arm(profile);
        let mut reference = arm(profile);
        for _ in 0..32 {
            advance(&mut armed, &mut reference, 64);
        }
        let table = armed.audio.inner.audio.renderer.table_id();
        let epoch = armed.audio.inner.audio.renderer.epoch();
        let now = armed.audio.inner.audio.renderer.clock().as_u64();
        let (_, held) = armed
            .control
            .submit_note_on(&mut armed.control_port, note_on(now, 67))
            .unwrap();
        let (_, reference_held) = reference
            .control
            .submit_note_on(&mut reference.control_port, note_on(now, 67))
            .unwrap();
        advance(&mut armed, &mut reference, 64);
        for (round, shape) in [RELOCATED, Shape::BASE, RELOCATED, Shape::BASE]
            .into_iter()
            .enumerate()
        {
            // A future onset is still staged in audio ingress at every boundary.
            let future_at = armed.audio.inner.audio.renderer.clock().as_u64() + 160;
            let (_, future) = armed
                .control
                .submit_note_on(
                    &mut armed.control_port,
                    note_on(future_at, 71 + u8::try_from(round).unwrap()),
                )
                .unwrap();
            let (_, reference_future) = reference
                .control
                .submit_note_on(
                    &mut reference.control_port,
                    note_on(future_at, 71 + u8::try_from(round).unwrap()),
                )
                .unwrap();
            let at = at_offset(&armed, 128);
            // The fixed law refuses a structural edit and selects reset.
            let refused = armed
                .control
                .prepare_continuation(shaped_targets(profile, shape), || Some(at), BYTES, RECORDS)
                .unwrap_err();
            assert!(matches!(
                refused.0,
                MixedContinuationPrepareError::Proof(ContinuationError::Plan)
            ));
            assert!(refused.0.selects_reset());
            assert!(armed.control.continuation_pending.is_none());
            let minted = (
                armed.audio.inner.audio.live_minter.0.minted,
                armed.audio.inner.audio.compiled_minter.0.minted,
            );
            let packet = armed
                .control
                .prepare_structural_continuation(refused.1, || Some(at), BYTES, RECORDS)
                .unwrap();
            assert_relocated(&armed, &packet);
            let plan = packet.plan_id();
            armed.audio.offer_continuation(packet).unwrap();
            let mut sounding = false;
            for frames in [1, 63, 7, 121, 64, 128, 3, 253] {
                sounding |= advance_sounding(&mut armed, &mut reference, frames);
            }
            assert!(sounding, "the comparison spans audible output");
            collect_installed(&mut armed, plan, at);
            assert_eq!(armed.audio.inner.audio.renderer.table_id(), table);
            assert_eq!(armed.audio.inner.audio.renderer.epoch(), epoch);
            // The actual minters were relabelled, not reconstructed: the future onset
            // that published after B minted on the same authority as the reference.
            assert_eq!(
                armed.audio.inner.audio.live_minter.0.minted,
                reference.audio.inner.audio.live_minter.0.minted
            );
            assert!(armed.audio.inner.audio.live_minter.0.minted >= minted.0);
            assert_eq!(
                armed.audio.inner.audio.compiled_minter.0.minted,
                reference.audio.inner.audio.compiled_minter.0.minted
            );
            assert_eq!(counters(&armed), (0, 0));
            assert_eq!(counters(&armed), counters(&reference));
            let now = armed.audio.inner.audio.renderer.clock();
            key_up(&mut armed, now, future);
            key_up(&mut reference, now, reference_future);
            advance(&mut armed, &mut reference, 64);
        }
        let now = armed.audio.inner.audio.renderer.clock();
        key_up(&mut armed, now, held);
        key_up(&mut reference, now, reference_held);
        while armed.audio.inner.audio.renderer.clock().as_u64() < 16640 {
            advance(&mut armed, &mut reference, 128);
        }
        assert!(armed.audio.fault().is_none());
        assert_eq!(counters(&armed), (0, 0));
        assert_eq!(armed.audio.live_holds_outstanding(), EventCount::NONE);
        assert_eq!(
            armed.audio.ingress_counters(),
            reference.audio.ingress_counters()
        );
        assert!(
            armed
                .control
                .join(
                    armed.audio,
                    Some(armed.control_port),
                    Some(armed.audio_port)
                )
                .is_ok()
        );
    }
}

#[test]
fn structural_continuation_relabels_scoped_restores_in_force_and_in_running_loop_templates() {
    use crate::transport::LoopInterval;
    let profile = profile(48_000.0);
    let mut armed = arm(profile);
    let mut reference = arm(profile);
    for _ in 0..8 {
        advance(&mut armed, &mut reference, 64);
    }
    let at = at_offset(&armed, 128);
    let start = PlanPosition::new(128);
    let interval = LoopInterval::new(start, PlanPosition::new(228)).unwrap();
    for rig in [&mut armed, &mut reference] {
        let offer = rig
            .control
            .prepare_loop_activation(at, start, interval, at, MixedActivationKind::Seek)
            .unwrap();
        rig.audio.offer_activation(offer).unwrap();
    }
    for _ in 0..8 {
        advance(&mut armed, &mut reference, 64);
    }
    for rig in [&mut armed, &mut reference] {
        let retired = rig.audio.take_retired_activation().unwrap();
        let _receipt = rig.control.collect_activation(retired).unwrap();
    }
    let restores = |armed: &Armed| {
        let inner = &armed.audio.inner;
        inner
            .events
            .iter()
            .chain(
                inner
                    .loop_program
                    .iter()
                    .flat_map(|program| &program.events),
            )
            .filter_map(|event| match event.payload {
                MixedCompiledPayload::Restore(restore) => Some(restore),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let before = restores(&armed);
    assert!(
        before.len() >= 2,
        "both the list in force and the template restore"
    );
    let wraps = armed.audio.compiled_loop().wraps();
    let at = at_offset(&armed, 128);
    let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    assert_relocated(&armed, &packet);
    let plan = packet.plan_id();
    armed.audio.offer_continuation(packet).unwrap();
    for _ in 0..16 {
        for frames in [7, 57, 128] {
            advance(&mut armed, &mut reference, frames);
        }
    }
    assert!(armed.audio.compiled_loop().wraps() > wraps);
    collect_installed(&mut armed, plan, at);
    let after = restores(&armed);
    assert_eq!(before.len(), after.len());
    let partition = &armed.audio.inner.audio.partition;
    for (old, new) in before.iter().zip(&after) {
        assert_ne!(old.slot().index(), new.slot().index());
        assert_eq!(new.slot().plan(), plan);
        assert_eq!(old.instances(), new.instances(), "the span is unchanged");
        assert!(partition.has_restoration(new.slot(), new.instances()));
    }
    // A relabelled template restore reaching a foreign or wrong-span target would be
    // counted here at each later wrap rather than restored.
    assert_eq!(counters(&armed), (0, 0));
    assert_eq!(counters(&armed), counters(&reference));
}

#[test]
fn structural_refusals_select_reset_only_for_changed_meaning_and_never_mutate() {
    let profile = profile(48_000.0);
    let mut armed = arm(profile);
    let mut reference = arm(profile);
    for _ in 0..8 {
        advance(&mut armed, &mut reference, 64);
    }
    let now = armed.audio.inner.audio.renderer.clock().as_u64();
    let (_, _held) = armed
        .control
        .submit_note_on(&mut armed.control_port, note_on(now, 67))
        .unwrap();
    let (_, _reference_held) = reference
        .control
        .submit_note_on(&mut reference.control_port, note_on(now, 67))
        .unwrap();
    advance(&mut armed, &mut reference, 64);
    let old = armed.control.inner.control.plan.id();
    let unchanged = |armed: &Armed| {
        assert!(armed.control.continuation_pending.is_none());
        assert_eq!(armed.control.inner.control.plan.id(), old);
        assert_eq!(armed.audio.inner.audio.renderer.plan().id(), old);
    };
    // Changed voice meaning: the only reset-selecting refusal here.
    let at = at_offset(&armed, 128);
    let changed = Shape {
        frequency: 330.0,
        ..RELOCATED
    };
    let refused = armed
        .control
        .prepare_structural_continuation(
            shaped_targets(profile, changed),
            || Some(at),
            BYTES,
            RECORDS,
        )
        .unwrap_err();
    assert!(matches!(
        refused.0,
        MixedContinuationPrepareError::Proof(ContinuationError::Plan)
    ));
    assert!(refused.0.selects_reset());
    unchanged(&armed);
    // Byte and record budgets surface as declined edits, never reset.
    let mut incoming = shaped_targets(profile, RELOCATED);
    for bytes in [0, 64, 4096] {
        let refused = armed
            .control
            .prepare_structural_continuation(
                incoming,
                || Some(at),
                PreparedBytes::measured(bytes),
                RECORDS,
            )
            .unwrap_err();
        assert!(!refused.0.selects_reset(), "{bytes}: {:?}", refused.0);
        unchanged(&armed);
        incoming = refused.1;
    }
    for records in [0, 1, 16] {
        let refused = armed
            .control
            .prepare_structural_continuation(
                incoming,
                || Some(at),
                BYTES,
                RecordCount::measured(records),
            )
            .unwrap_err();
        assert!(!refused.0.selects_reset(), "{records}: {:?}", refused.0);
        unchanged(&armed);
        incoming = refused.1;
    }
    advance(&mut armed, &mut reference, 64);
    // The smallest cold-admissible record allowance still under-counts the actual
    // ingress and event traversal; audio refuses it at B without mutation.
    let at = at_offset(&armed, 128);
    let (mut low, mut high) = (1_u32, RECORDS.get());
    while low < high {
        let middle = low + (high - low) / 2;
        match armed.control.prepare_structural_continuation(
            incoming,
            || Some(at),
            BYTES,
            RecordCount::measured(middle),
        ) {
            Ok(packet) => {
                let _retired = armed.control.cancel_continuation(packet).unwrap();
                incoming = shaped_targets(profile, RELOCATED);
                high = middle;
            }
            Err(refused) => {
                assert!(!refused.0.selects_reset());
                incoming = refused.1;
                low = middle + 1;
            }
        }
    }
    let packet = armed
        .control
        .prepare_structural_continuation(incoming, || Some(at), BYTES, RecordCount::measured(low))
        .unwrap();
    armed.audio.offer_continuation(packet).unwrap();
    for _ in 0..4 {
        advance(&mut armed, &mut reference, 64);
    }
    let packet = armed.audio.take_retired_continuation().unwrap();
    assert_eq!(
        packet.outcome(),
        Some(MixedContinuationOutcome::Refused(
            MixedContinuationRefusal::Records
        ))
    );
    let _retired = armed.control.collect_continuation(packet).unwrap();
    unchanged(&armed);
    // An admitted retry installs on the same owners.
    let at = at_offset(&armed, 128);
    let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    let plan = packet.plan_id();
    armed.audio.offer_continuation(packet).unwrap();
    for _ in 0..4 {
        advance(&mut armed, &mut reference, 64);
    }
    collect_installed(&mut armed, plan, at);
    assert_eq!(counters(&armed), (0, 0));
}

#[test]
fn structural_cancellation_and_withdrawal_release_cold_and_allow_continuation_and_activation() {
    let profile = profile(48_000.0);
    let mut armed = arm(profile);
    let mut reference = arm(profile);
    for _ in 0..8 {
        advance(&mut armed, &mut reference, 64);
    }
    let old = armed.control.inner.control.plan.id();
    let at = at_offset(&armed, 1024);
    let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    assert!(armed.control.continuation_metadata.is_some());
    let retired = armed.control.cancel_continuation(packet).unwrap();
    assert_eq!(
        retired.outcome(),
        Some(MixedContinuationOutcome::Refused(
            MixedContinuationRefusal::Cancelled
        ))
    );
    assert!(armed.control.continuation_metadata.is_none());
    drop(retired);
    let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    armed.audio.offer_continuation(packet).unwrap();
    let mut returned = None;
    assert_eq!(
        count_allocs(|| returned = armed.audio.withdraw_continuation()),
        0
    );
    let retired = armed
        .control
        .collect_continuation(returned.unwrap())
        .unwrap();
    assert_eq!(
        retired.outcome(),
        Some(MixedContinuationOutcome::Refused(
            MixedContinuationRefusal::Cancelled
        ))
    );
    assert_eq!(armed.control.inner.control.plan.id(), old);
    advance(&mut armed, &mut reference, 64);
    let at = at_offset(&armed, 128);
    let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    let plan = packet.plan_id();
    armed.audio.offer_continuation(packet).unwrap();
    for _ in 0..4 {
        advance(&mut armed, &mut reference, 64);
    }
    collect_installed(&mut armed, plan, at);
    activate_both(&mut armed, &mut reference);
    assert_eq!(counters(&armed), (0, 0));
}

fn activate_both(armed: &mut Armed, reference: &mut Armed) {
    let at = at_offset(armed, 128);
    for rig in [&mut *armed, &mut *reference] {
        let offer = rig
            .control
            .prepare_activation(at, PlanPosition::new(256), at, MixedActivationKind::Seek)
            .unwrap();
        rig.audio.offer_activation(offer).unwrap();
    }
    for _ in 0..8 {
        advance(armed, reference, 64);
    }
    for rig in [&mut *armed, &mut *reference] {
        let receipt = rig
            .control
            .collect_activation(rig.audio.take_retired_activation().unwrap())
            .unwrap();
        assert!(matches!(
            receipt.outcome(),
            crate::stream::MixedActivationOutcome::Adopted(_)
        ));
    }
    for _ in 0..4 {
        advance(armed, reference, 64);
    }
}

#[test]
fn abandoned_structural_packets_recover_without_allocation_then_continue_and_activate() {
    for installed in [false, true] {
        let profile = profile(48_000.0);
        let mut armed = arm(profile);
        let mut reference = arm(profile);
        for _ in 0..8 {
            advance(&mut armed, &mut reference, 64);
        }
        let now = armed.audio.inner.audio.renderer.clock().as_u64();
        let (_, held) = armed
            .control
            .submit_note_on(&mut armed.control_port, note_on(now, 67))
            .unwrap();
        let (_, reference_held) = reference
            .control
            .submit_note_on(&mut reference.control_port, note_on(now, 67))
            .unwrap();
        advance(&mut armed, &mut reference, 64);
        let old = armed.control.inner.control.plan.id();
        let table = armed.audio.inner.audio.renderer.table_id();
        let at = armed.audio.inner.audio.renderer.clock();
        let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
        let new = packet.plan_id();
        if installed {
            armed.audio.offer_continuation(packet).unwrap();
            advance(&mut armed, &mut reference, 64);
            drop(armed.audio.take_retired_continuation().unwrap());
        } else {
            drop(packet);
        }
        let mut recovery = None;
        assert_eq!(
            count_allocs(|| {
                recovery = Some(
                    armed
                        .control
                        .recover_abandoned_continuation(&mut armed.audio),
                );
            }),
            0,
            "recovery promotes owned metadata without allocating or destroying"
        );
        assert_eq!(
            recovery.unwrap().unwrap(),
            Some(if installed {
                MixedContinuationRecovery::InstalledUnconfirmed { plan: new }
            } else {
                MixedContinuationRecovery::Unpublished
            })
        );
        let actual = if installed { new } else { old };
        assert_eq!(armed.control.inner.control.plan.id(), actual);
        assert_eq!(armed.audio.inner.audio.renderer.plan().id(), actual);
        assert_eq!(armed.audio.inner.audio.renderer.table_id(), table);
        assert!(Arc::ptr_eq(
            &armed.control.inner.control.partition,
            &armed.audio.inner.audio.partition
        ));
        assert_eq!(
            armed.control.inner.control.live_slot,
            armed.audio.inner.audio.note
        );
        for _ in 0..4 {
            advance(&mut armed, &mut reference, 64);
        }
        // A subsequent continuation and activation both run from the recovered owner.
        let at = at_offset(&armed, 128);
        let next = if installed { Shape::BASE } else { RELOCATED };
        let packet = prepare_structural(&mut armed, profile, next, at);
        assert!(packet.proof.structural.is_some());
        let plan = packet.plan_id();
        armed.audio.offer_continuation(packet).unwrap();
        for _ in 0..4 {
            advance(&mut armed, &mut reference, 64);
        }
        collect_installed(&mut armed, plan, at);
        activate_both(&mut armed, &mut reference);
        let now = armed.audio.inner.audio.renderer.clock();
        key_up(&mut armed, now, held);
        key_up(&mut reference, now, reference_held);
        for _ in 0..8 {
            advance(&mut armed, &mut reference, 64);
        }
        assert_eq!(counters(&armed), (0, 0));
        assert!(
            armed
                .control
                .join(
                    armed.audio,
                    Some(armed.control_port),
                    Some(armed.audio_port)
                )
                .is_ok()
        );
    }
}

/// A test-only numeric retag: old index i becomes new index i. It is the shortcut the
/// structural law must never take.
#[derive(Clone, Copy)]
struct NumericRetag {
    old: PlanId,
    new: PlanId,
}
impl ProspectiveBindings for NumericRetag {
    fn old_plan(self) -> PlanId {
        self.old
    }
    fn new_plan(self) -> PlanId {
        self.new
    }
    fn accepts_note(self, slot: crate::plan::NoteSlot) -> bool {
        slot.plan() == self.old
    }
    fn accepts_parameter(self, slot: crate::plan::ParameterSlot) -> bool {
        slot.plan() == self.old
    }
    fn note(self, slot: crate::plan::NoteSlot) -> crate::plan::NoteSlot {
        crate::plan::NoteSlot::new(self.new, slot.index())
    }
    fn parameter(self, slot: crate::plan::ParameterSlot) -> crate::plan::ParameterSlot {
        crate::plan::ParameterSlot::new(self.new, slot.index())
    }
}

#[test]
fn a_numeric_retag_is_refused_and_would_diverge_from_the_reference() {
    let profile = profile(48_000.0);
    let mut armed = arm(profile);
    let mut reference = arm(profile);
    for _ in 0..8 {
        advance(&mut armed, &mut reference, 64);
    }
    let future_at = armed.audio.inner.audio.renderer.clock().as_u64() + 160;
    for rig in [&mut armed, &mut reference] {
        let (_, _future) = rig
            .control
            .submit_note_on(&mut rig.control_port, note_on(future_at, 71))
            .unwrap();
    }
    let at = at_offset(&armed, 64);
    advance(&mut armed, &mut reference, 64);
    assert_eq!(armed.audio.inner.audio.renderer.clock(), at);
    let mut packet = prepare_structural(&mut armed, profile, RELOCATED, at);
    let shortcut = NumericRetag {
        old: packet.proof.old,
        new: packet.proof.new,
    };
    assert_eq!(
        armed.audio.inner.continuation_preflight(&packet, shortcut),
        Err(MixedContinuationRefusal::Storage)
    );
    // Mutation control: force the shortcut past preflight. The staged future onset
    // now names the successor's dormant global gate and never sounds.
    let owner = &mut *packet;
    armed.audio.inner.install_continuation(
        shortcut,
        &owner.proof,
        &mut owner.prepared,
        &mut owner.audio_partition,
    );
    let mut diverged = false;
    for _ in 0..8 {
        let mut actual = [0.0; 64];
        let mut expected = [0.0; 64];
        callback(&mut armed.audio, &mut armed.audio_port, &mut actual).unwrap();
        callback(
            &mut reference.audio,
            &mut reference.audio_port,
            &mut expected,
        )
        .unwrap();
        diverged |= actual != expected;
    }
    assert!(diverged, "the reference comparison detects a numeric retag");
}

#[test]
fn redirected_note_or_group_bindings_refuse_at_the_boundary_without_mutation() {
    for redirect_group in [false, true] {
        let profile = profile(48_000.0);
        let mut armed = arm(profile);
        let mut reference = arm(profile);
        for _ in 0..8 {
            advance(&mut armed, &mut reference, 64);
        }
        let old = armed.control.inner.control.plan.id();
        let at = at_offset(&armed, 128);
        let mut packet = prepare_structural(&mut armed, profile, RELOCATED, at);
        if redirect_group {
            let group = armed.control.inner.control.partition.restoration_groups()[0];
            let MixedContinuationBindings::Structural(parameters) = &mut packet.bindings else {
                panic!("structural bindings");
            };
            assert!(parameters.replace_destination_for_test(group.parameter(), None));
        } else {
            let gate = armed.control.inner.control.live_slot;
            assert!(packet.proof.notes.replace_destination_for_test(gate, None));
        }
        armed.audio.offer_continuation(packet).unwrap();
        for _ in 0..4 {
            advance(&mut armed, &mut reference, 64);
        }
        let packet = armed.audio.take_retired_continuation().unwrap();
        assert_eq!(
            packet.outcome(),
            Some(MixedContinuationOutcome::Refused(
                MixedContinuationRefusal::Storage
            ))
        );
        let _retired = armed.control.collect_continuation(packet).unwrap();
        assert_eq!(armed.control.inner.control.plan.id(), old);
        assert_eq!(armed.audio.inner.audio.renderer.plan().id(), old);
        let at = at_offset(&armed, 128);
        let packet = prepare_structural(&mut armed, profile, RELOCATED, at);
        let plan = packet.plan_id();
        armed.audio.offer_continuation(packet).unwrap();
        for _ in 0..4 {
            advance(&mut armed, &mut reference, 64);
        }
        collect_installed(&mut armed, plan, at);
    }
}

#[test]
fn retained_global_state_continues_and_a_recreated_global_starts_fresh() {
    let mut migrated = Vec::new();
    for recreated in [false, true] {
        let profile = profile(48_000.0);
        let base = Shape {
            global_delay: Some(NodeId::new(45)),
            ..Shape::BASE
        };
        let mut armed = arm_shape(profile, base);
        let mut reference = arm_shape(profile, base);
        for _ in 0..16 {
            advance(&mut armed, &mut reference, 64);
        }
        let at = at_offset(&armed, 128);
        let next = Shape {
            global_delay: Some(NodeId::new(if recreated { 46 } else { 45 })),
            ..RELOCATED
        };
        let packet = prepare_structural(&mut armed, profile, next, at);
        migrated.push(
            packet
                .proof
                .structural
                .as_ref()
                .unwrap()
                .global
                .records()
                .get(),
        );
        let plan = packet.plan_id();
        armed.audio.offer_continuation(packet).unwrap();
        advance(&mut armed, &mut reference, 128);
        let mut diverged = false;
        for _ in 0..16 {
            let mut actual = [0.0; 64];
            let mut expected = [0.0; 64];
            assert_eq!(
                count_allocs(
                    || callback(&mut armed.audio, &mut armed.audio_port, &mut actual).unwrap()
                ),
                0
            );
            callback(
                &mut reference.audio,
                &mut reference.audio_port,
                &mut expected,
            )
            .unwrap();
            diverged |= actual != expected;
        }
        assert_eq!(
            diverged, recreated,
            "only the recreated global delay loses its tail"
        );
        collect_installed(&mut armed, plan, at);
        assert_eq!(counters(&armed), (0, 0));
    }
    assert_eq!(
        migrated[0],
        migrated[1] + 1,
        "only the retained authored delay migrates"
    );
}
