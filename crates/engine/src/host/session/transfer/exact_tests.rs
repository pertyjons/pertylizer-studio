//! Address-family and custody witnesses through actual session handoff.
use super::*;
use crate::{
    ir::NodeId,
    quantities::{ChannelLayout, EventCount, MidiNote, Velocity},
    render::AudioBlockMut,
    schedule::exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
    },
    time::FrameCount,
};
use tests::{limits, notes_plan, profile};

fn exact(plan: &CompiledPlan) -> AdmittedExactCompiledStream {
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let a = issuer.issue().unwrap();
    let b = issuer.issue().unwrap();
    let slot = plan.resolve_note(NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let on = |note, velocity| ExactCompiledPayload::NoteOn {
        slot,
        key,
        note,
        velocity: Velocity::new(velocity).unwrap(),
        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
    };
    let off = |note| ExactCompiledPayload::NoteOff { slot, key, note };
    // A's earlier release must leave the newer, louder equal-key B intact.
    let events = [
        (0, on(a, 0.25)),
        (64, on(b, 0.75)),
        (128, off(a)),
        (256, off(b)),
    ]
    .map(|(at, payload)| ExactPlanEvent::new(PlanPosition::new(at), payload));
    AdmittedExactCompiledStream::admit(plan, &issuer, &events).unwrap()
}
fn setup_exact() -> (SessionControl, SessionAudio) {
    let (plan, _) = notes_plan();
    let stream = exact(&plan);
    SessionControl::prepare_exact(plan.into(), stream.try_copy().unwrap(), profile(), limits())
        .unwrap()
}
fn render(audio: &mut SessionAudio, samples: &mut [f32]) {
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
fn witness_limits() -> ContinuationLimits {
    ContinuationLimits {
        maximum_transition_records: crate::quantities::RecordCount::limit(256).unwrap(),
        maximum_stamped_events: EventCount::limit(256).unwrap(),
        witness_bytes: PreparedBytes::limit(100_000).unwrap(),
        transition_bytes: PreparedBytes::limit(100_000).unwrap(),
    }
}

fn play(control: &mut SessionControl, audio: &mut SessionAudio, at: SampleTime) {
    let mut command = control.prepare_play(at).unwrap();
    let witness = witness_limits();
    assert!(matches!(
        command.prepare_continuation_witness(witness),
        Err(crate::plan::ContinuationError::Unavailable)
    ));
    audio.enqueue(command).unwrap();
}
fn collect(control: &mut SessionControl, audio: &mut SessionAudio) {
    while let Some(command) = audio.take_completed() {
        assert!(matches!(
            control.collect(command).unwrap().outcome,
            SessionOutcome::Applied { .. }
        ));
    }
}

#[test]
fn exact_session_handoff_preserves_crossing_equal_key_lifetimes_and_rejects_witnesses() {
    for partition in [1, 37, 64, 256] {
        let (mut control, mut audio) = setup_exact();
        play(&mut control, &mut audio, SampleTime::ZERO);
        let mut output = [0.0; 384];
        for chunk in output.chunks_mut(partition) {
            render(&mut audio, chunk);
        }
        collect(&mut control, &mut audio);
        // The existing renderer starts with one quantum of prepared output carry.
        assert!(output[..64].iter().all(|v| *v == 0.0));
        assert!(output[64..128].iter().all(|v| *v == 0.25));
        assert!(output[128..192].iter().all(|v| *v == 1.0));
        assert!(output[192..320].iter().all(|v| *v == 0.75));
        assert!(output[320..].iter().all(|v| *v == 0.0));
        assert!(!control.has_outstanding());
        assert_eq!(audio.publication_faults(), 0);
    }
}

#[test]
fn exact_running_reset_uses_actual_fade_acknowledgement_and_cold_collection() {
    use replacement::{PlanReplacementOutcome, RunningEditMode, RunningReplacementRequest};
    let (mut control, mut audio) = setup_exact();
    play(&mut control, &mut audio, SampleTime::ZERO);
    render(&mut audio, &mut [0.0; 128]);
    collect(&mut control, &mut audio);
    let old_epoch = audio.epoch();
    let (plan, _) = notes_plan();
    let stream = exact(&plan);
    let request = RunningReplacementRequest {
        profile: profile(),
        transfer: limits(),
        song_end: None,
        maximum_timeline_events: EventCount::limit(256).unwrap(),
        mode: RunningEditMode::Reset,
    };
    let at = audio.clock();
    let candidate = control
        .prepare_running_exact_replacement(plan.into(), stream, request, |_| Some(at))
        .unwrap();
    assert!(candidate.outcome().is_none());
    assert!(control.has_replacements());
    let mut candidate = audio.begin_running_replacement(candidate).unwrap();
    assert!(
        candidate.outcome().is_none(),
        "begin is not fade completion"
    );
    let mut faded = [0.0; 64];
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            audio
                .render_running_replacement(
                    &mut candidate,
                    AudioBlockMut::new(&mut faded, 64, ChannelLayout::Mono).unwrap(),
                )
                .unwrap();
        }),
        0
    );
    assert!(matches!(
        candidate.outcome(),
        Some(PlanReplacementOutcome::Installed(_))
    ));
    assert_ne!(audio.epoch(), old_epoch);
    let receipt = control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        PlanReplacementOutcome::Installed(_)
    ));
    assert!(!control.has_replacements());
    assert_eq!(control.epoch(), audio.epoch());
    let mut future = [0.0; 192];
    render(&mut audio, &mut future);
    assert!(future[..128].iter().all(|v| *v == 0.75));
    assert!(future[128..].iter().all(|v| *v == 0.0));
}

#[test]
fn exact_stopped_refusal_preserves_incumbent_and_replacement_credit() {
    let (mut control, mut audio) = setup_exact();
    let (wrong, _) = notes_plan();
    let (plan, _) = notes_plan();
    let stream = exact(&wrong);
    assert!(
        control
            .prepare_exact_replacement(plan.into(), stream, profile(), limits())
            .is_err()
    );
    assert!(!control.has_replacements());
    play(&mut control, &mut audio, SampleTime::ZERO);
    let mut output = [0.0; 256];
    render(&mut audio, &mut output);
    collect(&mut control, &mut audio);
    assert!(output[192..].iter().all(|v| *v == 0.75));
    assert_eq!(audio.clock().as_u64(), FrameCount::new(192).as_u64());
}

#[test]
fn exact_stopped_installation_returns_real_credit_and_plays_successor_references() {
    let (mut control, mut audio) = setup_exact();
    // Drain only the renderer's initial output latency; transport is still stopped.
    render(&mut audio, &mut [0.0; 64]);
    let old_plan = audio.plan_id();
    let (plan, _) = notes_plan();
    let stream = exact(&plan);
    let candidate = control
        .prepare_exact_replacement(plan.into(), stream, profile(), limits())
        .unwrap();
    let mut returned = None;
    assert_eq!(
        crate::tests::render_allocation::count_allocs(|| {
            returned = Some(audio.install_replacement(candidate));
        }),
        0
    );
    let candidate = returned.unwrap().unwrap();
    assert!(matches!(
        candidate.outcome(),
        Some(replacement::PlanReplacementOutcome::Installed(_))
    ));
    let receipt = control.collect_replacement(candidate).unwrap();
    assert!(matches!(
        receipt.outcome,
        replacement::PlanReplacementOutcome::Installed(_)
    ));
    assert_ne!(audio.plan_id(), old_plan);
    assert_eq!(control.plan_id(), audio.plan_id());
    assert!(!control.has_replacements());
    let at = audio.clock();
    play(&mut control, &mut audio, at);
    let mut samples = [0.0; 256];
    render(&mut audio, &mut samples);
    collect(&mut control, &mut audio);
    assert!(samples[128..].iter().all(|sample| *sample == 0.75));
}

#[test]
fn exact_ordered_stop_is_applied_without_allocation_or_lost_receipts() {
    let (mut control, mut audio) = setup_exact();
    play(&mut control, &mut audio, SampleTime::ZERO);
    audio
        .enqueue(control.prepare_stop(SampleTime::new(128)).unwrap())
        .unwrap();
    let mut samples = [0.0; 384];
    for block in samples.chunks_mut(37) {
        render(&mut audio, block);
    }
    let mut completed = Vec::new();
    while let Some(command) = audio.take_completed() {
        completed.push(control.collect(command).unwrap());
    }
    assert_eq!(completed.len(), 2);
    assert_eq!(completed[1].boundary.command, SessionCommand::Stop);
    assert_eq!(
        completed[1].outcome,
        SessionOutcome::Applied {
            position: PlanPosition::new(128)
        }
    );
    assert_eq!(
        control.snapshot().playback,
        PlaybackState::Stopped(PlanPosition::new(128))
    );
    assert!(samples[64..128].iter().all(|sample| *sample == 0.25));
    assert!(samples[128..192].iter().all(|sample| *sample == 1.0));
    assert!(samples[192..].iter().all(|sample| *sample == 0.0));
    assert!(!control.has_outstanding());
}

#[test]
fn exact_running_continuation_requests_refuse_before_credit_or_incumbent_change() {
    use replacement::{PlanReplacementError, RunningEditMode, RunningReplacementRequest};
    let (mut control, mut audio) = setup_exact();
    let (mut reference_control, mut reference_audio) = setup_exact();
    play(&mut control, &mut audio, SampleTime::ZERO);
    play(
        &mut reference_control,
        &mut reference_audio,
        SampleTime::ZERO,
    );
    let mut initial = [0.0; 128];
    let mut reference = [0.0; 128];
    render(&mut audio, &mut initial);
    render(&mut reference_audio, &mut reference);
    assert_eq!(initial, reference);
    collect(&mut control, &mut audio);
    collect(&mut reference_control, &mut reference_audio);
    let original = (
        control.plan_id(),
        control.epoch(),
        control.generation(),
        control.snapshot(),
    );
    for mode in [
        RunningEditMode::ResetWithWitness(witness_limits()),
        RunningEditMode::ContinueOrReset(witness_limits()),
    ] {
        let (plan, _) = notes_plan();
        let stream = exact(&plan);
        let at = audio.clock();
        let result = control.prepare_running_exact_replacement(
            plan.into(),
            stream,
            RunningReplacementRequest {
                profile: profile(),
                transfer: limits(),
                song_end: None,
                maximum_timeline_events: EventCount::limit(256).unwrap(),
                mode,
            },
            |_| Some(at),
        );
        assert!(matches!(
            result,
            Err(PlanReplacementError::Continuation(
                crate::plan::ContinuationError::Unavailable
            ))
        ));
        assert!(!control.has_replacements());
        assert_eq!(
            (
                control.plan_id(),
                control.epoch(),
                control.generation(),
                control.snapshot()
            ),
            original
        );
    }
    render(&mut audio, &mut initial);
    render(&mut reference_audio, &mut reference);
    assert_eq!(initial, reference);
}
