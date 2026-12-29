//! Tests for `SessionControl::prepare_play_at` and the coalescing live-parameter lane
//! on `SessionAudio` and `PreparedPlanReplacement`.

use super::*;
use crate::compile::{RenderConfig, compile};
use crate::host::live::{LiveInputError, UpdateStatus, UpdateVersion};
use crate::ir::{ExecutionScope, GraphIr, IrNodeKind, NodeId, PortId, SignalDomain, parameters};
use crate::quantities::{Amplitude, ChannelLayout, EventCount, ParameterValue, PreparedBytes};
use crate::render::AudioBlockMut;
use crate::schedule::exact::{
    AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
};
use replacement::{PlanReplacementOutcome, RunningEditMode, RunningReplacementRequest};
use tests::{limits, notes_plan, profile};

fn stereo_profile() -> HostProfile {
    HostProfile::harness(
        crate::quantities::SampleRate::new(48_000.0).unwrap(),
        crate::time::FrameCount::new(512),
        ChannelLayout::Stereo,
    )
    .unwrap()
}

fn trim_chain_plan(trims: usize) -> CompiledPlan {
    let mut builder = GraphIr::builder().node(
        NodeId::new(1),
        IrNodeKind::Constant {
            level: Amplitude::new(1.0).unwrap(),
        },
        ExecutionScope::Global,
    );
    let mut prev = NodeId::new(1);
    for idx in 0..trims {
        let id = NodeId::new(u32::try_from(idx + 2).unwrap());
        builder = builder
            .node(
                id,
                IrNodeKind::Trim {
                    level: Amplitude::new(1.0).unwrap(),
                },
                ExecutionScope::Global,
            )
            .connect(
                (prev, PortId::FIRST),
                (id, PortId::FIRST),
                SignalDomain::Audio,
            );
        prev = id;
    }
    let out = NodeId::new(u32::try_from(trims + 2).unwrap());
    let graph = builder
        .node(out, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (prev, PortId::FIRST),
            (out, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .unwrap();
    compile(&graph, &RenderConfig::new(stereo_profile()))
        .into_plan()
        .unwrap()
}

fn exact_notes(plan: &CompiledPlan) -> AdmittedExactCompiledStream {
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let slot = plan.resolve_note(NodeId::new(2)).unwrap();
    let key = crate::quantities::MidiNote::new(60).unwrap();
    let on = |note, velocity| ExactCompiledPayload::NoteOn {
        slot,
        key,
        note,
        velocity: crate::quantities::Velocity::new(velocity).unwrap(),
        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
    };
    let off = |note| ExactCompiledPayload::NoteOff { slot, key, note };
    let events = [
        (0, on(a, 0.25)),
        (64, on(b, 0.75)),
        (128, off(a)),
        (256, off(b)),
    ]
    .map(|(at, payload)| ExactPlanEvent::new(PlanPosition::new(at), payload));
    AdmittedExactCompiledStream::admit(plan, &issuer, &events).unwrap()
}

fn render_zero_alloc(audio: &mut SessionAudio, samples: &mut [f32]) {
    let frames = samples.len();
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            audio
                .render(AudioBlockMut::new(samples, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }),
        0
    );
}

fn render_zero_alloc_stereo(audio: &mut SessionAudio, samples: &mut [f32]) {
    let frames = samples.len() / 2;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            audio
                .render(AudioBlockMut::new(samples, frames, ChannelLayout::Stereo).unwrap())
                .unwrap();
        }),
        0
    );
}

fn collect_all(control: &mut SessionControl, audio: &mut SessionAudio) {
    while let Some(completed) = audio.take_completed() {
        assert!(matches!(
            control.collect(completed).unwrap().outcome,
            SessionOutcome::Applied { .. }
        ));
    }
}

#[test]
fn prepare_play_at_seeks_and_loops_exact_stream_while_playing() {
    let (plan, _) = notes_plan();
    let stream = exact_notes(&plan);
    let (mut control, mut audio) =
        SessionControl::prepare_exact(plan.into(), stream.try_copy().unwrap(), profile(), limits())
            .unwrap();

    // Start from position 64 directly (skipping the first quantum's 0.25 note).
    let start = control
        .prepare_play_at(SampleTime::ZERO, PlanPosition::new(64))
        .unwrap();
    audio.enqueue(start).unwrap();
    let mut first = [0.0; 128];
    render_zero_alloc(&mut audio, &mut first);
    collect_all(&mut control, &mut audio);
    // Leading priming quantum is silent; second quantum plays note B at 0.75.
    assert!(first[..64].iter().all(|s| *s == 0.0));
    assert!(first[64..128].iter().all(|s| *s == 0.75));
    assert_eq!(
        control.snapshot().playback,
        PlaybackState::Playing(StreamAnchor::new(SampleTime::ZERO, PlanPosition::new(64)))
    );

    // Loop wrap back to PlanPosition::ZERO while still Playing!
    let wrap_at = audio.clock();
    let wrap = control
        .prepare_play_at(wrap_at, PlanPosition::ZERO)
        .unwrap();
    audio.enqueue(wrap).unwrap();
    let mut wrapped = [0.0; 128];
    render_zero_alloc(&mut audio, &mut wrapped);
    collect_all(&mut control, &mut audio);
    // At wrap_at, ADR-0050 releases note B and starts note A (0.25), then B joins (1.0).
    assert!(wrapped[..64].iter().all(|s| *s == 0.25));
    assert!(wrapped[64..128].iter().all(|s| *s == 1.0));
    assert_eq!(
        control.snapshot().playback,
        PlaybackState::Playing(StreamAnchor::new(wrap_at, PlanPosition::ZERO))
    );
    assert!(matches!(
        control.prepare_play_at(audio.clock(), PlanPosition::new(u64::MAX)),
        Err(SessionError::Boundary)
    ));
    assert_eq!(audio.publication_faults(), 0);
}

#[test]
fn live_parameter_updates_coalesce_validate_and_are_partition_invariant() {
    let run_with_partition = |partition: usize| -> Vec<f32> {
        let plan = trim_chain_plan(1);
        let slot = plan
            .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
            .unwrap();
        let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
        let (mut control, mut audio) =
            SessionControl::prepare(plan.into(), stream, stereo_profile(), limits()).unwrap();
        audio
            .prepare_parameters(&[slot], PreparedBytes::measured(64 * 1024))
            .unwrap();

        let play = control.prepare_play(SampleTime::ZERO).unwrap();
        audio.enqueue(play).unwrap();

        let mut out = vec![0.0; 256 * 2];
        // Render first 128 frames (priming + 1 quantum at default trim 1.0).
        for chunk in out[..128 * 2].chunks_mut(partition * 2) {
            render_zero_alloc_stereo(&mut audio, chunk);
        }
        collect_all(&mut control, &mut audio);

        // Coalesce two updates before the next quantum boundary: v1 superseded by v2 (0.5).
        let v1 = UpdateVersion::new(1).unwrap();
        let v2 = UpdateVersion::new(2).unwrap();
        assert_eq!(
            audio
                .update_parameter(slot, v1, ParameterValue::new(0.25).unwrap())
                .unwrap(),
            None
        );
        assert_eq!(
            audio
                .update_parameter(slot, v2, ParameterValue::new(0.5).unwrap())
                .unwrap(),
            Some(v1)
        );
        assert_eq!(
            audio.parameter_status(slot),
            Some(UpdateStatus::Pending(v2))
        );
        assert_eq!(audio.applied_parameter(slot), None);

        // Monotonic version enforcement.
        assert!(matches!(
            audio.update_parameter(slot, v2, ParameterValue::new(0.5).unwrap()),
            Err(LiveInputError::Identity)
        ));

        for chunk in out[128 * 2..].chunks_mut(partition * 2) {
            render_zero_alloc_stereo(&mut audio, chunk);
        }
        assert_eq!(
            audio.parameter_status(slot),
            Some(UpdateStatus::Applied(v2))
        );
        assert_eq!(audio.applied_parameter(slot), Some(v2));
        assert_eq!(audio.publication_faults(), 0);
        out
    };

    let reference = run_with_partition(64);
    assert!(reference[..64 * 2].iter().all(|s| *s == 0.0));
    assert!(reference[64 * 2..128 * 2].iter().all(|s| *s == 1.0));
    assert!(reference[128 * 2..256 * 2].iter().all(|s| *s == 0.5));

    for partition in [1, 37, 128, 256] {
        assert_eq!(
            run_with_partition(partition),
            reference,
            "partition {partition} diverged from 64-frame reference"
        );
    }
}

#[test]
fn prepare_parameters_refuses_duplicates_sample_rate_budget_and_post_start() {
    let (plan, _) = notes_plan();
    let sustain = plan
        .resolve_parameter(NodeId::new(2), parameters::ENVELOPE_SUSTAIN)
        .unwrap();
    let gate = plan
        .resolve_parameter(NodeId::new(2), parameters::ENVELOPE_GATE)
        .unwrap();
    let stream = exact_notes(&plan);
    let (control, mut audio) =
        SessionControl::prepare_exact(plan.into(), stream.try_copy().unwrap(), profile(), limits())
            .unwrap();

    // Duplicate slot refused.
    assert!(matches!(
        audio.prepare_parameters(&[sustain, sustain], PreparedBytes::measured(64 * 1024)),
        Err(LiveInputError::Identity)
    ));
    // Sample-rate/note-owned slot refused.
    assert!(matches!(
        audio.prepare_parameters(&[gate], PreparedBytes::measured(64 * 1024)),
        Err(LiveInputError::Configuration)
    ));
    // Tiny byte ceiling refused.
    assert!(matches!(
        audio.prepare_parameters(&[sustain], PreparedBytes::measured(1)),
        Err(LiveInputError::Bytes)
    ));
    // Valid preparation succeeds once, second call refused.
    audio
        .prepare_parameters(&[sustain], PreparedBytes::measured(64 * 1024))
        .unwrap();
    assert!(matches!(
        audio.prepare_parameters(&[sustain], PreparedBytes::measured(64 * 1024)),
        Err(LiveInputError::Configuration)
    ));
    // Invalid unit value for NormalizedValue refused.
    assert!(matches!(
        audio.update_parameter(
            sustain,
            UpdateVersion::new(1).unwrap(),
            ParameterValue::new(1.5).unwrap(),
        ),
        Err(LiveInputError::Configuration)
    ));
    // Closing cancels pending updates and refuses further writes.
    let v1 = UpdateVersion::new(1).unwrap();
    audio
        .update_parameter(sustain, v1, ParameterValue::new(0.4).unwrap())
        .unwrap();
    audio.close_after_quiescence().unwrap();
    assert_eq!(
        audio.parameter_status(sustain),
        Some(UpdateStatus::Cancelled(v1))
    );
    assert!(matches!(
        audio.update_parameter(
            sustain,
            UpdateVersion::new(2).unwrap(),
            ParameterValue::new(0.2).unwrap(),
        ),
        Err(LiveInputError::Closed)
    ));
    let _ = control;
}

#[test]
fn burst_colliding_with_play_activation_paces_across_quanta_without_overrun() {
    let share = usize::try_from(
        stereo_profile()
            .limits()
            .events()
            .shares()
            .session_event_share()
            .get(),
    )
    .unwrap();
    // Plan admission caps total addressable parameters at `share - 1`.
    let count = share - 1;
    let plan = trim_chain_plan(count);
    let slots: Vec<_> = (0..count)
        .map(|idx| {
            plan.resolve_parameter(
                NodeId::new(u32::try_from(idx + 2).unwrap()),
                parameters::TRIM_LEVEL,
            )
            .unwrap()
        })
        .collect();
    // Place one compiled SetParameter event at position 0 so seeking to position 64
    // emits 1 catch-up restore + 1 release operation (= 2 Session units), leaving
    // `share - 2` units for live parameter updates on that quantum!
    let events = [crate::schedule::PlanEvent::new(
        PlanPosition::ZERO,
        crate::schedule::CompiledPayload::SetParameter {
            slot: slots[0],
            value: ParameterValue::new(0.8).unwrap(),
        },
    )];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, stereo_profile(), limits()).unwrap();
    audio
        .prepare_parameters(&slots, PreparedBytes::measured(1024 * 1024))
        .unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();

    // Render priming + 1 quantum first so initial Play is settled.
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Collide a seek to position 64 (spends 1 release op + 1 catch-up = 2 Session units)
    // with all `count = share - 1` slots dirty on the exact same quantum boundary!
    let seek_at = audio.clock();
    let seek = control
        .prepare_play_at(seek_at, PlanPosition::new(64))
        .unwrap();
    audio.enqueue(seek).unwrap();
    let v1 = UpdateVersion::new(1).unwrap();
    for &slot in &slots {
        audio
            .update_parameter(slot, v1, ParameterValue::new(0.99).unwrap())
            .unwrap();
    }
    // Render 1 quantum: seek spent `owed_release_charge` (1) + `catch_up` (all `share - 1`
    // parameters) = `share`, leaving 0 Session budget on this quantum -> 0 live slots drain
    // here (avoiding ShareOverrun!) and all `count` drain on the very next quantum.
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 64 * 2]);
    collect_all(&mut control, &mut audio);
    let applied_after_one = slots
        .iter()
        .filter(|&&slot| audio.applied_parameter(slot) == Some(v1))
        .count();
    assert_eq!(applied_after_one, 0);
    assert_eq!(audio.publication_faults(), 0);

    // Next quantum has full Session budget and drains all `count` dirty slots cleanly.
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 64 * 2]);
    for &slot in &slots {
        assert_eq!(audio.applied_parameter(slot), Some(v1));
        assert_eq!(
            audio.parameter_status(slot),
            Some(UpdateStatus::Applied(v1))
        );
    }
    assert!(matches!(
        control.prepare_play_at(audio.clock(), PlanPosition::new(u64::MAX)),
        Err(SessionError::Boundary)
    ));
    assert_eq!(audio.publication_faults(), 0);
}

#[test]
fn running_exact_replacement_cancels_outgoing_and_applies_seeded_successor_parameter() {
    let old_plan = trim_chain_plan(1);
    let old_slot = old_plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let old_issuer = ExactNoteIssuer::new().unwrap();
    let old_stream = AdmittedExactCompiledStream::admit(&old_plan, &old_issuer, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(old_plan.into(), old_stream, stereo_profile(), limits())
            .unwrap();
    audio
        .prepare_parameters(&[old_slot], PreparedBytes::measured(64 * 1024))
        .unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Queue an unrendered update on old owner that should be cancelled at swap.
    let old_v = UpdateVersion::new(1).unwrap();
    audio
        .update_parameter(old_slot, old_v, ParameterValue::new(0.1).unwrap())
        .unwrap();

    // Prepare successor plan and seed it with live trim 0.5 before installation.
    let new_plan = trim_chain_plan(1);
    let new_slot = new_plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let new_issuer = ExactNoteIssuer::new().unwrap();
    let new_stream = AdmittedExactCompiledStream::admit(&new_plan, &new_issuer, &[]).unwrap();
    let at = audio.clock();
    let mut candidate = control
        .prepare_running_exact_replacement(
            new_plan.into(),
            new_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    candidate
        .prepare_parameters(&[new_slot], PreparedBytes::measured(64 * 1024))
        .unwrap();
    let seed_v = UpdateVersion::new(1).unwrap();
    candidate
        .seed_parameter(new_slot, seed_v, ParameterValue::new(0.5).unwrap())
        .unwrap();

    let mut candidate = audio.begin_running_replacement(candidate).unwrap();
    let mut fade_and_after = [0.0; 128 * 2];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            audio
                .render_running_replacement(
                    &mut candidate,
                    AudioBlockMut::new(&mut fade_and_after, 128, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        }),
        0
    );
    let receipt = control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    // Seeded parameter took effect on the successor immediately (post-fade output is 0.5).
    assert_eq!(audio.applied_parameter(new_slot), Some(seed_v));
    assert!(fade_and_after[64 * 2..128 * 2].iter().all(|s| *s == 0.5));
    // Further live updates work on the installed successor.
    let next_v = UpdateVersion::new(2).unwrap();
    audio
        .update_parameter(new_slot, next_v, ParameterValue::new(0.25).unwrap())
        .unwrap();
    let mut after = [0.0; 64 * 2];
    render_zero_alloc_stereo(&mut audio, &mut after);
    assert_eq!(audio.applied_parameter(new_slot), Some(next_v));
    assert!(after.iter().all(|s| *s == 0.25));
    assert!(matches!(
        control.prepare_play_at(audio.clock(), PlanPosition::new(u64::MAX)),
        Err(SessionError::Boundary)
    ));
    assert_eq!(audio.publication_faults(), 0);
}

#[test]
fn oversized_callback_fault_cancels_pending_parameter_updates() {
    let plan = trim_chain_plan(1);
    let slot = plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, stereo_profile(), limits()).unwrap();
    audio
        .prepare_parameters(&[slot], PreparedBytes::measured(64 * 1024))
        .unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Queue a pending update, then trigger an oversized callback (513 > max 512 frames).
    let v1 = UpdateVersion::new(1).unwrap();
    audio
        .update_parameter(slot, v1, ParameterValue::new(0.25).unwrap())
        .unwrap();
    assert_eq!(
        audio.parameter_status(slot),
        Some(UpdateStatus::Pending(v1))
    );

    let mut oversized = vec![1.0; 513 * 2];
    let err = audio.render(AudioBlockMut::new(&mut oversized, 513, ChannelLayout::Stereo).unwrap());
    assert!(err.is_err());
    assert!(oversized.iter().all(|s| *s == 0.0));
    assert_eq!(
        audio.parameter_status(slot),
        Some(UpdateStatus::Cancelled(v1))
    );
    assert!(matches!(
        audio.update_parameter(
            slot,
            UpdateVersion::new(2).unwrap(),
            ParameterValue::new(0.5).unwrap(),
        ),
        Err(LiveInputError::Closed)
    ));
}

#[test]
fn continuing_replacement_refuses_when_live_parameter_lane_is_prepared() {
    let plan = trim_chain_plan(1);
    let slot = plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, stereo_profile(), limits()).unwrap();
    audio
        .prepare_parameters(&[slot], PreparedBytes::measured(64 * 1024))
        .unwrap();

    let witness_limits = ContinuationLimits {
        maximum_transition_records: crate::quantities::RecordCount::limit(256).unwrap(),
        maximum_stamped_events: EventCount::limit(256).unwrap(),
        witness_bytes: PreparedBytes::limit(100_000).unwrap(),
        transition_bytes: PreparedBytes::limit(100_000).unwrap(),
    };
    let mut play = control.prepare_play(SampleTime::ZERO).unwrap();
    play.prepare_continuation_witness(witness_limits).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Prepare a compatible continuation plan (different trim base) while a live lane is active.
    let mut builder = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Constant {
                level: Amplitude::new(1.0).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Trim {
                level: Amplitude::new(0.75).unwrap(),
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        );
    let _ = &mut builder;
    let next_plan = compile(
        &builder.build().unwrap(),
        &RenderConfig::new(stereo_profile()),
    )
    .into_plan()
    .unwrap();
    let next_stream = AdmittedCompiledStream::admit(&next_plan, &[]).unwrap();
    let at = audio.clock();
    let candidate = control
        .prepare_running_replacement(
            next_plan.into(),
            next_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::ContinueOrReset(witness_limits),
            },
            |_| Some(at),
        )
        .unwrap();
    assert_eq!(
        candidate.kind(),
        replacement::PlanReplacementKind::RunningCompatible
    );
    let candidate = audio.begin_running_replacement(candidate).unwrap();
    let receipt = control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Refused(replacement::PlanReplacementRefusal::Continuation(
            crate::plan::ContinuationError::Unavailable
        ))
    ));
    // Incumbent plan and live-parameter lane remain intact and usable!
    let v1 = UpdateVersion::new(1).unwrap();
    audio
        .update_parameter(slot, v1, ParameterValue::new(0.4).unwrap())
        .unwrap();
    let mut after = [0.0; 64 * 2];
    render_zero_alloc_stereo(&mut audio, &mut after);
    assert_eq!(audio.applied_parameter(slot), Some(v1));
    assert!(after.iter().all(|s| *s == 0.4));
}

#[test]
fn seeded_parameter_applies_during_fade_even_when_catch_up_fills_session_share() {
    let share = usize::try_from(
        stereo_profile()
            .limits()
            .events()
            .shares()
            .session_event_share()
            .get(),
    )
    .unwrap();
    let count = share - 1;
    let old_plan = trim_chain_plan(count);
    let old_issuer = ExactNoteIssuer::new().unwrap();
    let old_stream = AdmittedExactCompiledStream::admit(&old_plan, &old_issuer, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(old_plan.into(), old_stream, stereo_profile(), limits())
            .unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    // Advance past position 0 so the replacement successor has full catch-up (share - 1) + 1 release = share.
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    let new_plan = trim_chain_plan(count);
    let new_slots: Vec<_> = (0..count)
        .map(|idx| {
            new_plan
                .resolve_parameter(
                    NodeId::new(u32::try_from(idx + 2).unwrap()),
                    parameters::TRIM_LEVEL,
                )
                .unwrap()
        })
        .collect();
    let new_issuer = ExactNoteIssuer::new().unwrap();
    let new_stream = AdmittedExactCompiledStream::admit(&new_plan, &new_issuer, &[]).unwrap();
    let at = audio.clock();
    let mut candidate = control
        .prepare_running_exact_replacement(
            new_plan.into(),
            new_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    candidate
        .prepare_parameters(&new_slots, PreparedBytes::measured(1024 * 1024))
        .unwrap();
    let seed_v = UpdateVersion::new(1).unwrap();
    candidate
        .seed_parameter(new_slots[0], seed_v, ParameterValue::new(0.5).unwrap())
        .unwrap();

    let mut candidate = audio.begin_running_replacement(candidate).unwrap();
    // Render ONLY the 64-frame fade quantum: the final frame of the fade must already carry
    // the seeded 0.5 value and confirm `Applied(seed_v)` immediately!
    let mut fade = [0.0; 64 * 2];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            audio
                .render_running_replacement(
                    &mut candidate,
                    AudioBlockMut::new(&mut fade, 64, ChannelLayout::Stereo).unwrap(),
                )
                .unwrap();
        }),
        0
    );
    let receipt = control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert_eq!(audio.applied_parameter(new_slots[0]), Some(seed_v));
    assert_eq!(fade[63 * 2], 0.5);
    assert_eq!(fade[63 * 2 + 1], 0.5);
    assert!(matches!(
        control.prepare_play_at(audio.clock(), PlanPosition::new(u64::MAX)),
        Err(SessionError::Boundary)
    ));
    assert_eq!(audio.publication_faults(), 0);
}

#[test]
fn a_live_value_beats_the_timeline_in_the_same_quantum() {
    let plan = trim_chain_plan(1);
    let slot = plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let issuer = ExactNoteIssuer::new().unwrap();
    let events = [64, 128].map(|at| {
        ExactPlanEvent::new(
            PlanPosition::new(at),
            ExactCompiledPayload::SetParameter {
                slot,
                value: ParameterValue::new(0.9).unwrap(),
            },
        )
    });
    let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(plan.into(), stream, stereo_profile(), limits()).unwrap();
    audio
        .prepare_parameters(&[slot], PreparedBytes::measured(64 * 1024))
        .unwrap();
    audio
        .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    // The carry and the quantum at 0.
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    audio
        .update_parameter(
            slot,
            UpdateVersion::new(1).unwrap(),
            ParameterValue::new(0.5).unwrap(),
        )
        .unwrap();
    let mut tied = [0.0; 64 * 2];
    render_zero_alloc_stereo(&mut audio, &mut tied);
    let mut later = [0.0; 64 * 2];
    render_zero_alloc_stereo(&mut audio, &mut later);
    assert_eq!((tied[63 * 2], later[63 * 2]), (0.5, 0.9));
}

#[test]
fn invalid_continuation_render_cancels_pending_parameter_updates() {
    let plan = trim_chain_plan(1);
    let slot = plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let stream = AdmittedCompiledStream::admit(&plan, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare(plan.into(), stream, stereo_profile(), limits()).unwrap();
    audio
        .prepare_parameters(&[slot], PreparedBytes::measured(64 * 1024))
        .unwrap();

    let witness_limits = ContinuationLimits {
        maximum_transition_records: crate::quantities::RecordCount::limit(256).unwrap(),
        maximum_stamped_events: EventCount::limit(256).unwrap(),
        witness_bytes: PreparedBytes::limit(100_000).unwrap(),
        transition_bytes: PreparedBytes::limit(100_000).unwrap(),
    };
    let mut play = control.prepare_play(SampleTime::ZERO).unwrap();
    play.prepare_continuation_witness(witness_limits).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    let next_plan = trim_chain_plan(1);
    let next_stream = AdmittedCompiledStream::admit(&next_plan, &[]).unwrap();
    let at = audio.clock();
    let mut candidate = control
        .prepare_running_replacement(
            next_plan.into(),
            next_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::ContinueOrReset(witness_limits),
            },
            |_| Some(at),
        )
        .unwrap();
    assert_eq!(
        candidate.kind(),
        replacement::PlanReplacementKind::RunningCompatible
    );
    // Queue a pending live update, then call `render_running_replacement` directly with the
    // unbegun continuation candidate (invalid continuation render -> terminal fault).
    let v1 = UpdateVersion::new(1).unwrap();
    audio
        .update_parameter(slot, v1, ParameterValue::new(0.25).unwrap())
        .unwrap();
    let mut out = [1.0; 64 * 2];
    let err = audio.render_running_replacement(
        &mut candidate,
        AudioBlockMut::new(&mut out, 64, ChannelLayout::Stereo).unwrap(),
    );
    assert!(err.is_err());
    assert!(out.iter().all(|s| *s == 0.0));
    assert_eq!(
        audio.parameter_status(slot),
        Some(UpdateStatus::Cancelled(v1))
    );
    let _ = control.cancel_replacement(candidate);
}

#[test]
fn seed_parameter_refuses_stopped_target_and_same_quantum_compiled_collision_and_cancel_keeps_newest()
 {
    let share = usize::try_from(
        stereo_profile()
            .limits()
            .events()
            .shares()
            .session_event_share()
            .get(),
    )
    .unwrap();
    let count = share - 1;
    let old_plan = trim_chain_plan(count);
    let old_issuer = ExactNoteIssuer::new().unwrap();
    let old_stream = AdmittedExactCompiledStream::admit(&old_plan, &old_issuer, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(old_plan.into(), old_stream, stereo_profile(), limits())
            .unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // 1) Running reset whose song_end makes target Stopped refuses seed_parameter.
    let stopped_plan = trim_chain_plan(1);
    let stopped_slot = stopped_plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let stopped_issuer = ExactNoteIssuer::new().unwrap();
    let stopped_stream =
        AdmittedExactCompiledStream::admit(&stopped_plan, &stopped_issuer, &[]).unwrap();
    let at = audio.clock();
    let mut stopped_candidate = control
        .prepare_running_exact_replacement(
            stopped_plan.into(),
            stopped_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: Some(PlanPosition::new(64)),
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    stopped_candidate
        .prepare_parameters(&[stopped_slot], PreparedBytes::measured(64 * 1024))
        .unwrap();
    assert!(matches!(
        stopped_candidate.seed_parameter(
            stopped_slot,
            UpdateVersion::new(1).unwrap(),
            ParameterValue::new(0.5).unwrap(),
        ),
        Err(LiveInputError::Configuration)
    ));
    let _ = control.cancel_replacement(stopped_candidate).unwrap();

    // 2) Full-share catch-up fallback refuses when compiled stream writes the same slot
    //    in the very first quantum (`PlanPosition::new(at.as_u64())`).
    let colliding_plan = trim_chain_plan(count);
    let colliding_slots: Vec<_> = (0..count)
        .map(|idx| {
            colliding_plan
                .resolve_parameter(
                    NodeId::new(u32::try_from(idx + 2).unwrap()),
                    parameters::TRIM_LEVEL,
                )
                .unwrap()
        })
        .collect();
    let colliding_issuer = ExactNoteIssuer::new().unwrap();
    let colliding_events = [
        ExactPlanEvent::new(
            PlanPosition::new(at.as_u64()),
            ExactCompiledPayload::SetParameter {
                slot: colliding_slots[0],
                value: ParameterValue::new(0.9).unwrap(),
            },
        ),
        // Intra-quantum write after the boundary (at + 1) takes effect on the NEXT
        // quantum for quantum-rate slots, so slot 1 CAN be seeded during the fade!
        ExactPlanEvent::new(
            PlanPosition::new(at.as_u64() + 1),
            ExactCompiledPayload::SetParameter {
                slot: colliding_slots[1],
                value: ParameterValue::new(0.9).unwrap(),
            },
        ),
    ];
    let colliding_stream =
        AdmittedExactCompiledStream::admit(&colliding_plan, &colliding_issuer, &colliding_events)
            .unwrap();
    let mut candidate = control
        .prepare_running_exact_replacement(
            colliding_plan.into(),
            colliding_stream,
            RunningReplacementRequest {
                profile: stereo_profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    candidate
        .prepare_parameters(&colliding_slots, PreparedBytes::measured(1024 * 1024))
        .unwrap();
    assert!(matches!(
        candidate.seed_parameter(
            colliding_slots[0],
            UpdateVersion::new(1).unwrap(),
            ParameterValue::new(0.5).unwrap(),
        ),
        Err(LiveInputError::Capacity)
    ));

    // 3) Slot 1 (no compiled write at position 128) succeeds via catch-up fallback (staged=v1),
    //    then after begin_running_replacement a newer pending v2 is queued, and closing
    //    reports Cancelled(v2) rather than overwriting with older staged v1!
    let v1 = UpdateVersion::new(1).unwrap();
    let v2 = UpdateVersion::new(2).unwrap();
    candidate
        .seed_parameter(colliding_slots[1], v1, ParameterValue::new(0.5).unwrap())
        .unwrap();
    let mut candidate = audio.begin_running_replacement(candidate).unwrap();
    audio
        .update_parameter(colliding_slots[1], v2, ParameterValue::new(0.25).unwrap())
        .unwrap();
    audio
        .interrupt_running_reset_after_quiescence(&mut candidate)
        .unwrap();
    assert_eq!(
        audio.parameter_status(colliding_slots[1]),
        Some(UpdateStatus::Cancelled(v2))
    );
    let _ = control.collect_replacement(candidate);
}

#[test]
fn seed_parameters_is_atomic_when_group_exceeds_first_quantum_share() {
    let profile = stereo_profile();
    let share = usize::try_from(
        profile
            .limits()
            .events()
            .shares()
            .session_event_share()
            .get(),
    )
    .unwrap();
    // `catch_up` restores every parameter in the plan (`share - 2`) plus
    // `owed_release_charge == 1`, leaving exactly 1 unit of first-quantum Session pending budget.
    let count = share - 2;
    let plan = trim_chain_plan(count);
    let slots: Vec<_> = (0..count)
        .map(|idx| {
            plan.resolve_parameter(
                NodeId::new(u32::try_from(idx + 2).unwrap()),
                parameters::TRIM_LEVEL,
            )
            .unwrap()
        })
        .collect();
    let issuer = ExactNoteIssuer::new().unwrap();
    let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(plan.clone().into(), stream, profile, limits()).unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Compiled writes on `slots[0]` and `slots[1]` at `PlanPosition::new(at)` prevent
    // catch-up override fallback on either slot, forcing both to require pending budget.
    let at = audio.clock();
    let events = [
        ExactPlanEvent::new(
            PlanPosition::new(at.as_u64()),
            ExactCompiledPayload::SetParameter {
                slot: slots[0],
                value: ParameterValue::new(0.75).unwrap(),
            },
        ),
        ExactPlanEvent::new(
            PlanPosition::new(at.as_u64()),
            ExactCompiledPayload::SetParameter {
                slot: slots[1],
                value: ParameterValue::new(0.75).unwrap(),
            },
        ),
    ];
    let new_issuer = ExactNoteIssuer::new().unwrap();
    let new_stream = AdmittedExactCompiledStream::admit(&plan, &new_issuer, &events).unwrap();
    let mut candidate = control
        .prepare_running_exact_replacement(
            plan.into(),
            new_stream,
            RunningReplacementRequest {
                profile,
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(512).unwrap(),
                mode: RunningEditMode::Reset,
            },
            |_| Some(at),
        )
        .unwrap();
    candidate
        .prepare_parameters(&slots, PreparedBytes::measured(2 * 1024 * 1024))
        .unwrap();

    // Seeding a 2-slot group when only 1 pending unit remains must fail with Capacity AND
    // leave BOTH slots untouched (neither version advanced nor pending queued).
    let v1 = UpdateVersion::new(1).unwrap();
    let group = &slots[..2];
    assert!(matches!(
        candidate.seed_parameters(group, v1, ParameterValue::new(0.5).unwrap()),
        Err(LiveInputError::Capacity)
    ));

    // Prove neither slot in `group` had its version advanced AND that group admission reserves
    // pending budget for slots that cannot use catch-up regardless of slot order: `slots[2]`
    // (catch-up-capable) followed by `slots[0]` (requires the single remaining pending unit)
    // must succeed together at the SAME `v1`.
    candidate
        .seed_parameters(&[slots[2], slots[0]], v1, ParameterValue::new(0.5).unwrap())
        .unwrap();

    let _ = control.cancel_replacement(candidate);
}

#[test]
fn override_command_catch_up_preserves_live_override_on_full_share_seek() {
    let profile = stereo_profile();
    let share = usize::try_from(
        profile
            .limits()
            .events()
            .shares()
            .session_event_share()
            .get(),
    )
    .unwrap();
    // `share - 1` trim stages + `owed_release_charge == 1` consumes 100% of Session share
    // on the activation quantum (leaving 0 units for `drain_into`).
    let count = share - 1;
    let plan = trim_chain_plan(count);
    let first_slot = plan
        .resolve_parameter(NodeId::new(2), parameters::TRIM_LEVEL)
        .unwrap();
    let issuer = ExactNoteIssuer::new().unwrap();
    let stream = AdmittedExactCompiledStream::admit(&plan, &issuer, &[]).unwrap();
    let (mut control, mut audio) =
        SessionControl::prepare_exact(plan.into(), stream, profile, limits()).unwrap();
    let play = control.prepare_play(SampleTime::ZERO).unwrap();
    audio.enqueue(play).unwrap();
    render_zero_alloc_stereo(&mut audio, &mut [0.0; 128 * 2]);
    collect_all(&mut control, &mut audio);

    // Seek back to 0 while overriding `first_slot`'s catch-up in place to 0.0.
    let mut seek = control
        .prepare_play_at(audio.clock(), PlanPosition::ZERO)
        .unwrap();
    assert!(
        control
            .override_command_catch_up(&mut seek, first_slot, ParameterValue::ZERO)
            .unwrap()
    );
    audio.enqueue(seek).unwrap();

    // Very first activation quantum must output exact silence (0.0) without needing any
    // extra Session share beyond the already-budgeted catch-up batch.
    let mut out = [1.0f32; 64 * 2];
    render_zero_alloc_stereo(&mut audio, &mut out);
    collect_all(&mut control, &mut audio);
    assert!(out.iter().all(|s| *s == 0.0));
    assert_eq!(audio.publication_faults(), 0);
}
