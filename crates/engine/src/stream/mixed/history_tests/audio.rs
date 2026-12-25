//! Private one-shot audio and its faults.
use super::*;

fn one_shot_rehearsal(
    partition: &[usize],
    compiled_first: bool,
) -> (Vec<f32>, MixedOneShotRenderReport) {
    let prepared = bound_with_compiled_note_held_at_boundary(compiled_first);
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(100))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let live = audio
        .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
        .expect("one admitted test live onset");
    assert_eq!(audio.audio.live_minter.resolve(live), Resolution::Live);
    let mut samples = vec![0.0_f32; partition.iter().sum()];
    let mut offset = 0;
    for &frames in partition {
        let end = offset + frames;
        let output = AudioBlockMut::new(&mut samples[offset..end], frames, ChannelLayout::Mono)
            .expect("mono block");
        let allocator_events = crate::tests::render_allocation::count_allocs(|| {
            audio.render_private(output).expect("private render");
        });
        assert_eq!(allocator_events, 0, "callback allocated or deallocated");
        offset = end;
    }
    assert_eq!(audio.audio.live_minter.resolve(live), Resolution::Live);
    (samples, audio.report())
}

#[test]
fn private_one_shot_audio_is_partition_invariant_with_live_held_across_boundary() {
    let one = [512];
    let sixty_four = [64; 8];
    let tiny = [8; 64];
    let irregular = [7, 63, 90, 1, 256, 95];
    for compiled_first in [true, false] {
        let (reference, report) = one_shot_rehearsal(&one, compiled_first);
        assert!(report.adopted);
        assert!(!report.faulted);
        assert_eq!(report.releases_charged, EventCount::measured(1));
        assert_eq!(report.released_compiled, HeldNoteCount::measured(1));
        assert!(report.restoration_charged.get() > 0);
        assert!(report.suffix_charged.get() > 0);
        assert_eq!(report.completed_quanta, QuantumCount::measured(7));
        assert!(reference.iter().any(|sample| *sample != 0.0));
        for partition in [&sixty_four[..], &tiny[..], &irregular[..]] {
            let (samples, candidate_report) = one_shot_rehearsal(partition, compiled_first);
            assert_eq!(samples, reference);
            assert_eq!(candidate_report, report);
        }
    }
}

#[test]
fn private_one_shot_audio_waits_for_a_new_quantum_before_adoption() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut samples = [0.0_f32; 128];
    let first = AudioBlockMut::new(&mut samples[..64], 64, ChannelLayout::Mono).expect("first");
    audio.render_private(first).expect("carry only");
    assert_eq!(audio.audio.renderer.clock(), SampleTime::ZERO);
    assert!(!audio.report().adopted);
    let second = AudioBlockMut::new(&mut samples[64..], 64, ChannelLayout::Mono).expect("second");
    audio.render_private(second).expect("old quantum");
    assert_eq!(audio.audio.renderer.clock(), SampleTime::new(64));
    assert!(
        !audio.report().adopted,
        "ending exactly at boundary stays pending"
    );
    let mut next = [0.0_f32; 1];
    let output = AudioBlockMut::new(&mut next, 1, ChannelLayout::Mono).expect("new quantum");
    audio.render_private(output).expect("boundary quantum");
    assert!(audio.report().adopted);
    assert_eq!(audio.report().completed_quanta, QuantumCount::measured(2));
}

#[test]
fn private_one_shot_audio_refuses_wrong_shape_without_changing_the_fixed_boundary() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut wrong = [0.25_f32; 2];
    let block = AudioBlockMut::new(&mut wrong, 1, ChannelLayout::Stereo).expect("stereo block");
    assert_eq!(
        audio.render_private(block),
        Err(MixedOneShotRenderError::OutputShape)
    );
    assert_eq!(wrong, [0.25; 2]);
    assert_eq!(audio.audio.renderer.clock(), SampleTime::ZERO);
    assert!(!audio.report().faulted);
    let mut correct = [0.0_f32; 129];
    let block = AudioBlockMut::new(&mut correct, 129, ChannelLayout::Mono).expect("mono block");
    audio.render_private(block).expect("same fixed boundary");
    assert!(audio.report().adopted);
    assert_eq!(audio.report().effective_anchor.time(), SampleTime::new(64));
}

#[test]
fn private_one_shot_terminal_capsule_preflight_still_allows_original_pair_teardown() {
    for corrupt in ["plan", "epoch", "table"] {
        let (prepared, candidate) = one_shot_with_boundary_on(true);
        let foreign = bound(false);
        let (control, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        match corrupt {
            "plan" => audio.capsule.plan = foreign.owner.control.plan.id(),
            "epoch" => audio.capsule.epoch = foreign.epoch(),
            "table" => audio.capsule.table = foreign.table_id(),
            _ => panic!("known field"),
        }
        let mut samples = [1.0_f32; 1];
        let error = audio
            .render_private(
                AudioBlockMut::new(&mut samples, 1, ChannelLayout::Mono).expect("block"),
            )
            .expect_err("capsule mismatch");
        assert_eq!(error, MixedOneShotRenderError::Pairing, "{corrupt}");
        assert_eq!(samples, [0.0]);
        assert!(!audio.report().adopted);
        let MixedCollection::Ended(ended) = control.collect(audio).expect("original pair teardown")
        else {
            panic!("terminal owner must end");
        };
        assert_eq!(ended.end, MixedCollectionEnd::Faulted);
        assert_eq!(ended.report.fault, Some(error));
        assert!(ended.sounding.compiled().is_empty());
    }
}

#[test]
fn private_one_shot_already_faulted_renderer_refuses_before_publication() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut scratch = [1.0_f32; 1];
    let mut scratch_block =
        AudioBlockMut::new(&mut scratch, 1, ChannelLayout::Mono).expect("scratch");
    audio
        .audio
        .renderer
        .terminal_mixed_fault(&mut scratch_block);
    let mut samples = [1.0_f32; 1];
    let error = audio
        .render_private(AudioBlockMut::new(&mut samples, 1, ChannelLayout::Mono).expect("block"))
        .expect_err("renderer already faulted");
    assert_eq!(error, MixedOneShotRenderError::RendererFaulted);
    assert_eq!(samples, [0.0]);
    assert_eq!(audio.report().completed_quanta, QuantumCount::NONE);
    let MixedCollection::Ended(ended) = control.collect(audio).expect("terminal teardown") else {
        panic!("terminal owner must end");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(ended.report.fault, Some(error));
}

#[test]
fn private_one_shot_head_fault_silences_call_and_keeps_candidate_unadopted() {
    let (prepared, candidate) = one_shot_with_boundary_on_at(true, SampleTime::new(65));
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut before = [0.0_f32; 128];
    audio
        .render_private(AudioBlockMut::new(&mut before, 128, ChannelLayout::Mono).expect("old"))
        .expect("first old quantum");
    assert_eq!(audio.audio.renderer.clock(), SampleTime::new(64));
    assert_eq!(audio.timing.effective(), SampleTime::new(128));
    let stale = audio.events[0];
    audio.events.push(stale);
    let mut samples = [1.0_f32; 65];
    let error = audio
        .render_private(
            AudioBlockMut::new(&mut samples, 65, ChannelLayout::Mono).expect("crossing call"),
        )
        .expect_err("old event misses head clock");
    assert_eq!(
        error,
        MixedOneShotRenderError::MissedEvent {
            event: stale.envelope().time(),
            clock: SampleTime::new(64),
        }
    );
    assert!(samples.iter().all(|sample| *sample == 0.0));
    assert!(!audio.report().adopted);
    assert_eq!(audio.adoption_after_quanta, None);
    assert_eq!(audio.report().completed_quanta, QuantumCount::measured(1));
    let MixedCollection::Ended(ended) = control.collect(audio).expect("terminal teardown") else {
        panic!("head fault must end");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert!(ended.boundary_ended.is_empty());
    assert_eq!(ended.sounding.compiled().len(), 1);
}

#[test]
fn private_one_shot_audio_boundary_fault_silences_complete_callback_and_stays_terminal() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    audio.audio.compiled_ended.clear();
    let mut samples = [1.0_f32; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("block");
    assert_eq!(
        audio.render_private(block),
        Err(MixedOneShotRenderError::Boundary(
            crate::render::MixedBoundaryReleaseError::EndedStorage
        ))
    );
    assert!(samples.iter().all(|sample| *sample == 0.0));
    assert_eq!(audio.report().completed_quanta, QuantumCount::measured(1));
    assert!(!audio.report().adopted);
    assert!(audio.report().faulted);
    assert_eq!(
        audio.report().fault,
        Some(MixedOneShotRenderError::Boundary(
            crate::render::MixedBoundaryReleaseError::EndedStorage
        ))
    );
    assert!(audio.capsule.retired_anchor.is_none());
    let mut later = [1.0_f32; 64];
    let block = AudioBlockMut::new(&mut later, 64, ChannelLayout::Mono).expect("later block");
    assert_eq!(
        audio.render_private(block),
        Err(MixedOneShotRenderError::Faulted)
    );
    assert!(later.iter().all(|sample| *sample == 0.0));
}

#[test]
fn private_one_shot_audio_leaves_old_boundary_event_in_retired_list() {
    let prepared = bound_with_events(true, |note| {
        vec![
            PlanEvent::new(
                PlanPosition::new(63),
                CompiledPayload::NoteOn {
                    slot: note,
                    key: key(60),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(64),
                CompiledPayload::NoteOff {
                    slot: note,
                    key: key(60),
                },
            ),
        ]
    });
    let history = prepared
        .prepare_history(SampleTime::new(64), PlanPosition::new(100))
        .expect("history");
    let suffix = prepared.prepare_suffix(history).expect("suffix");
    let candidate = prepared.stamp_suffix(suffix).expect("stamp");
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut samples = [0.0_f32; 192];
    let block = AudioBlockMut::new(&mut samples, 192, ChannelLayout::Mono).expect("block");
    audio.render_private(block).expect("cross boundary");
    assert_eq!(audio.capsule.retired_next, Some(1));
    assert_eq!(audio.capsule.events.len(), 2);
    assert_eq!(
        audio.capsule.events[1].envelope().time(),
        SampleTime::new(64)
    );
    assert_eq!(audio.audio.renderer.diagnostics().orphan_note_events(), 0);
}

#[test]
fn private_one_shot_audio_publication_fault_after_adoption_reports_reached_charges() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let restoration = candidate.restoration_count;
    let session = restoration
        .checked_add(EventCount::measured(1))
        .expect("one release");
    let profile = profile_with_session_share(session);
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &profile)
        .expect("exact Session share");
    // Fault injection after admission: treat the first suffix event as another
    // Session restoration. No production path can mutate the sealed capsule.
    audio.capsule.restoration_count = session;
    let mut samples = [1.0_f32; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("block");
    let error = audio.render_private(block).expect_err("Session overrun");
    assert!(matches!(
        error,
        MixedOneShotRenderError::Publication(crate::publish::PublicationFault::ShareOverrun {
            class: crate::publish::ProducerClass::Session,
            ..
        })
    ));
    assert!(samples.iter().all(|sample| *sample == 0.0));
    let report = audio.report();
    assert!(report.adopted && report.faulted);
    assert_eq!(report.releases_charged, EventCount::measured(1));
    assert_eq!(report.fault, Some(error));
    assert_eq!(report.restoration_charged, restoration);
    assert_eq!(report.suffix_charged, EventCount::NONE);
    assert_eq!(report.completed_quanta, QuantumCount::measured(1));
    assert_eq!(
        report.retired_anchor,
        Some(StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO))
    );
}

#[test]
fn private_one_shot_audio_later_quantum_fault_silences_earlier_output() {
    let (prepared, candidate) = one_shot_with_boundary_on(false);
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let share = mixed_profile()
        .limits()
        .events()
        .shares()
        .compiled_event_share();
    let original = *audio.capsule.events.last().expect("compiled suffix");
    let MixedCompiledPayload::On { token, .. } = original.payload() else {
        panic!("compiled suffix onset");
    };
    // Bends on the held suffix note resolve through the audio token table.
    let late = MixedCompiledEvent::new(
        EventEnvelope::new(
            original.envelope().epoch(),
            SampleTime::new(128),
            original.envelope().source(),
        ),
        MixedCompiledPayload::Bend(token, Cents::ZERO),
    );
    // Fault injection after admission, without a producer API that could offer it.
    audio
        .capsule
        .events
        .extend(std::iter::repeat_n(late, share.get() as usize + 1));
    let mut samples = [1.0_f32; 320];
    let block = AudioBlockMut::new(&mut samples, 320, ChannelLayout::Mono).expect("block");
    let error = audio
        .render_private(block)
        .expect_err("later Compiled overrun");
    assert!(matches!(
        error,
        MixedOneShotRenderError::Publication(crate::publish::PublicationFault::ShareOverrun {
            class: crate::publish::ProducerClass::Compiled,
            ..
        })
    ));
    assert!(samples.iter().all(|sample| *sample == 0.0));
    let report = audio.report();
    assert!(report.adopted && report.faulted);
    assert_eq!(report.fault, Some(error));
    assert_eq!(report.completed_quanta, QuantumCount::measured(2));
    assert_eq!(
        report.suffix_charged,
        share
            .checked_add(EventCount::measured(1))
            .expect("charge count")
    );
}

#[test]
fn private_one_shot_audio_displacement_fault_keeps_cause_and_counter() {
    let (prepared, candidate) = one_shot_with_boundary_on_at(true, SampleTime::new(32));
    let (_, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let index = audio.capsule.events.len() - 1;
    let event = audio.capsule.events[index];
    // Fault injection after off-thread admission; the real candidate cannot overflow.
    audio.capsule.events[index] = MixedCompiledEvent::new(
        EventEnvelope::new(
            event.envelope().epoch(),
            SampleTime::new(u64::MAX),
            event.envelope().source(),
        ),
        event.payload(),
    );
    let mut samples = [1.0_f32; 256];
    let block = AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("block");
    let error = audio.render_private(block).expect_err("shift overflow");
    assert_eq!(
        error,
        MixedOneShotRenderError::Displacement(MixedEffectiveTimeError::EventTimeUnrepresentable {
            event_index: index,
            time: SampleTime::new(u64::MAX),
            shift: FrameCount::new(32),
        })
    );
    assert_eq!(audio.report().fault, Some(error));
    assert_eq!(audio.audio.renderer.diagnostics().displacement_faults(), 1);
    assert!(samples.iter().all(|sample| *sample == 0.0));
}

#[test]
fn private_one_shot_audio_preserves_held_live_output_after_compiled_release() {
    for compiled_first in [true, false] {
        let prepared = bound_with_compiled_note_held_at_boundary(compiled_first);
        let plan = std::sync::Arc::clone(&prepared.owner.control.plan);
        let partition = std::sync::Arc::clone(&prepared.owner.control.partition);
        let epoch = prepared.epoch();
        let table = prepared.table_id();
        let anchor = prepared.owner.control.anchor;
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(256))
            .expect("closed compiled history");
        let suffix = prepared.prepare_suffix(history).expect("empty suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("stamp");
        let (_, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        let live = audio
            .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
            .expect("test live onset");
        let mut reference =
            PreparedRenderer::prepare(plan, anchor, epoch, table).expect("reference renderer");
        assert!(reference.bind_mixed_partition(partition));
        let live_event = TimedEvent::new(
            EventEnvelope::new(epoch, SampleTime::ZERO, TestOrigin::Simulated),
            EventPayload::Note {
                identity: live,
                edge: NoteEdge::On {
                    slot: audio.audio.note,
                    key: key(48),
                    velocity: Velocity::FULL,
                    articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                },
            },
        );
        let mut mixed = [0.0_f32; 256];
        let mixed_output = AudioBlockMut::new(&mut mixed, 256, ChannelLayout::Mono).expect("mixed");
        audio.render_private(mixed_output).expect("mixed render");
        let mut live_only = [0.0_f32; 256];
        let reference_output =
            AudioBlockMut::new(&mut live_only, 256, ChannelLayout::Mono).expect("live reference");
        reference
            .render(reference_output, TimedEvents::new(&[live_event]))
            .expect("live render");
        assert!(audio.report().adopted);
        assert_eq!(audio.report().released_compiled, HeldNoteCount::measured(1));
        // The first output quantum is the initial carry. Frames 64..128 hold
        // the old compiled note; frames 128..192 are the adoption quantum.
        assert_ne!(&mixed[64..128], &live_only[64..128]);
        assert_eq!(&mixed[128..], &live_only[128..]);
        assert!(live_only[128..].iter().any(|sample| *sample != 0.0));
    }
}
