//! Collection, teardown and adopted pairs.
use super::*;

#[test]
fn private_mixed_sounding_snapshot_separates_unpublished_and_boundary_released_identities() {
    for compiled_first in [true, false] {
        let prepared = bound_with_compiled_note_held_at_boundary(compiled_first);
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(256))
            .expect("history");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("stamp");
        let (_, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        let live = audio
            .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
            .expect("mint test-live identity");
        let before = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("bound registry");
        assert!(before.compiled().is_empty());
        assert!(before.live().is_empty(), "minting is not sounding");
        assert!(
            audio.audio.compiled_minter.live_identities().is_empty(),
            "no compiled occurrence exists before audio publishes it"
        );

        let mut old_output = [0.0_f32; 128];
        let block = AudioBlockMut::new(&mut old_output, 128, ChannelLayout::Mono).expect("old");
        audio.render_private(block).expect("old quantum");
        let minted = audio.audio.compiled_minter.live_identities();
        assert_eq!(minted.len(), 1);
        let compiled = minted[0];
        let sounding = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("stopped old quantum");
        assert_eq!(
            sounding
                .compiled()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![compiled]
        );
        assert_eq!(
            sounding
                .live()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![live]
        );

        let mut boundary_output = [0.0_f32; 1];
        let block =
            AudioBlockMut::new(&mut boundary_output, 1, ChannelLayout::Mono).expect("boundary");
        audio.render_private(block).expect("adopted quantum");
        let after = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("stopped adopted quantum");
        assert!(after.compiled().is_empty());
        assert_eq!(
            after
                .live()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![live]
        );
        assert_eq!(audio.report().released_compiled, HeldNoteCount::measured(1));
        assert_eq!(
            audio.audio.compiled_ended[0].map(|note| note.identity),
            Some(compiled),
            "boundary-ended identity remains separate from current sounding notes"
        );
    }
}

#[test]
fn private_pending_collection_discards_unpublished_reservations() {
    for compiled_first in [true, false] {
        let (prepared, candidate) = one_shot_with_boundary_on(compiled_first);
        let (control, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        let unpublished = audio
            .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
            .expect("test-live reservation");
        let MixedCollection::Ended(ended) = control.collect(audio).expect("pending teardown")
        else {
            panic!("pending owner must not resume");
        };
        assert_eq!(ended.end, MixedCollectionEnd::Pending);
        assert!(ended.sounding.compiled().is_empty());
        assert!(ended.sounding.live().is_empty());
        assert!(ended.boundary_ended.is_empty());
        assert_eq!(ended.unpublished_live, Some(unpublished));
    }
}

#[test]
fn private_teardown_keeps_charged_but_unregistered_live_distinct() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let live = audio
        .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
        .expect("test-live reservation");
    // Model a renderer refusal after the arbiter accepted the Live charge but
    // before the registry admitted the note.
    audio.test_live_spent = true;
    audio.fault = Some(MixedOneShotRenderError::RendererFaulted);
    let MixedCollection::Ended(ended) = control.collect(audio).expect("terminal teardown") else {
        panic!("faulted owner must end");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert_eq!(ended.unpublished_live, None);
    assert_eq!(ended.charged_unregistered_live, Some(live));
}

#[test]
fn private_pending_collection_classifies_sounding_compiled_and_live_separately() {
    for compiled_first in [true, false] {
        let prepared = bound_with_compiled_note_held_at_boundary(compiled_first);
        let history = prepared
            .prepare_history(SampleTime::new(64), PlanPosition::new(256))
            .expect("history");
        let suffix = prepared.prepare_suffix(history).expect("suffix");
        let candidate = prepared.stamp_suffix(suffix).expect("stamp");
        let (control, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("arm");
        let live = audio
            .arm_test_live_on(SampleTime::ZERO, key(48), Velocity::FULL)
            .expect("live onset");
        let mut samples = [0.0_f32; 128];
        audio
            .render_private(
                AudioBlockMut::new(&mut samples, 128, ChannelLayout::Mono).expect("old"),
            )
            .expect("before boundary");
        let MixedCollection::Ended(ended) = control.collect(audio).expect("pending teardown")
        else {
            panic!("pending owner must end");
        };
        assert_eq!(ended.end, MixedCollectionEnd::Pending);
        assert_eq!(ended.compiled_minted.len(), 1);
        assert_eq!(
            ended
                .sounding
                .compiled()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            ended.compiled_minted
        );
        assert_eq!(
            ended
                .sounding
                .live()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![live]
        );
        assert!(ended.boundary_ended.is_empty());
        assert_eq!(ended.unpublished_live, None);
    }
}

#[test]
fn private_collection_returns_crossed_pending_pairs_unchanged() {
    let (first, candidate_a) = one_shot_with_boundary_on(true);
    let (second, candidate_b) = one_shot_with_boundary_on(false);
    let (control_a, audio_a) = first
        .arm_one_shot(candidate_a, &mixed_profile())
        .expect("first");
    let (control_b, audio_b) = second
        .arm_one_shot(candidate_b, &mixed_profile())
        .expect("second");
    let refused = control_a.collect(audio_b).expect_err("crossed pair");
    assert_eq!(refused.reason, MixedCollectionError::CrossedPair);
    let MixedCollectionRefusal {
        control: control_a,
        audio: audio_b,
        ..
    } = *refused;
    assert!(matches!(
        control_a.collect(audio_a),
        Ok(MixedCollection::Ended(_))
    ));
    assert!(matches!(
        control_b.collect(audio_b),
        Ok(MixedCollection::Ended(_))
    ));
}

#[test]
fn private_collection_uses_birth_pairing_even_when_capsule_names_other_owner() {
    let (first, candidate_a) = one_shot_with_boundary_on(true);
    let (second, candidate_b) = one_shot_with_boundary_on(false);
    let (control_a, audio_a) = first
        .arm_one_shot(candidate_a, &mixed_profile())
        .expect("first");
    let (control_b, mut audio_b) = second
        .arm_one_shot(candidate_b, &mixed_profile())
        .expect("second");
    audio_b.capsule.plan = control_a.control.plan.id();
    audio_b.capsule.epoch = control_a.control.epoch;
    audio_b.capsule.table = control_a.control.table;
    let refused = control_a.collect(audio_b).expect_err("crossed birth pair");
    assert_eq!(refused.reason, MixedCollectionError::CrossedPair);
    let MixedCollectionRefusal {
        control: control_a,
        audio: audio_b,
        ..
    } = *refused;
    assert!(matches!(
        control_a.collect(audio_a),
        Ok(MixedCollection::Ended(_))
    ));
    assert!(matches!(
        control_b.collect(audio_b),
        Ok(MixedCollection::Ended(_))
    ));
}

#[test]
fn private_collection_returns_crossed_adopted_pairs_unchanged() {
    let (first, candidate_a) = one_shot_with_boundary_on(true);
    let (second, candidate_b) = one_shot_with_boundary_on(false);
    let (control_a, mut audio_a) = first
        .arm_one_shot(candidate_a, &mixed_profile())
        .expect("first");
    let (control_b, mut audio_b) = second
        .arm_one_shot(candidate_b, &mixed_profile())
        .expect("second");
    for audio in [&mut audio_a, &mut audio_b] {
        let mut samples = [0.0_f32; 129];
        audio
            .render_private(
                AudioBlockMut::new(&mut samples, 129, ChannelLayout::Mono).expect("block"),
            )
            .expect("adopt");
        assert!(audio.report().adopted);
    }
    let refused = control_a
        .collect(audio_b)
        .expect_err("crossed adopted pair");
    assert_eq!(refused.reason, MixedCollectionError::CrossedPair);
    let MixedCollectionRefusal {
        control: control_a,
        audio: audio_b,
        ..
    } = *refused;
    for result in [control_a.collect(audio_a), control_b.collect(audio_b)] {
        let MixedCollection::Resumed { control, audio, .. } = result.expect("correct rejoin")
        else {
            panic!("healthy adopted pair must resume");
        };
        let ended = control.teardown(*audio).expect("final teardown");
        assert_eq!(ended.end, MixedCollectionEnd::ResumedTeardown);
    }
}

#[test]
fn private_collection_never_promotes_corrupted_adopted_capsule() {
    for corrupt in ["plan", "epoch", "table"] {
        let (prepared, candidate) = one_shot_with_boundary_on(true);
        let foreign = bound(false);
        let (control, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        let mut samples = [0.0_f32; 129];
        audio
            .render_private(
                AudioBlockMut::new(&mut samples, 129, ChannelLayout::Mono).expect("block"),
            )
            .expect("adopted render");
        assert!(audio.report().adopted);
        match corrupt {
            "plan" => audio.capsule.plan = foreign.owner.control.plan.id(),
            "epoch" => audio.capsule.epoch = foreign.epoch(),
            "table" => audio.capsule.table = foreign.table_id(),
            _ => panic!("known field"),
        }
        let MixedCollection::Ended(ended) = control.collect(audio).expect("correct pair") else {
            panic!("corrupted capsule must not promote: {corrupt}");
        };
        assert_eq!(ended.end, MixedCollectionEnd::PromotionRefused, "{corrupt}");
        assert!(!ended.report.faulted);
        assert_eq!(ended.boundary_ended.len(), 1);
        assert_eq!(ended.sounding.compiled().len(), 1);
    }
}

#[test]
fn private_resumed_terminal_pairing_fault_can_teardown_with_boundary_history() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let foreign = bound(false);
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("private arm");
    let mut samples = [0.0_f32; 129];
    audio
        .render_private(AudioBlockMut::new(&mut samples, 129, ChannelLayout::Mono).expect("block"))
        .expect("adopted render");
    let MixedCollection::Resumed {
        control, mut audio, ..
    } = control.collect(audio).expect("healthy rejoin")
    else {
        panic!("healthy adopted pair must resume");
    };
    audio.capsule.table = foreign.table_id();
    let mut later = [1.0_f32; 1];
    let error = audio
        .render_private(AudioBlockMut::new(&mut later, 1, ChannelLayout::Mono).expect("later"))
        .expect_err("capsule table mismatch");
    assert_eq!(error, MixedOneShotRenderError::Pairing);
    assert_eq!(later, [0.0]);
    let ended = control
        .teardown(*audio)
        .expect("original resumed pair teardown");
    assert_eq!(ended.end, MixedCollectionEnd::ResumedTeardown);
    assert_eq!(ended.report.fault, Some(error));
    assert_eq!(ended.boundary_ended.len(), 1);
}

#[test]
fn private_adopted_collection_moves_only_anchor_and_sequence_and_reclaims_retired_list() {
    for compiled_first in [true, false] {
        let (prepared, candidate) =
            one_shot_with_boundary_on_at(compiled_first, SampleTime::new(65));
        let (control, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        let mut before = [0.0_f32; 192];
        audio
            .render_private(AudioBlockMut::new(&mut before, 192, ChannelLayout::Mono).expect("old"))
            .expect("old quanta");
        assert!(!audio.report().adopted);
        let original = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("old sounding");
        assert_eq!(original.compiled().len(), 1);
        let original = original.compiled()[0].identity;
        let mut boundary = [0.0_f32; 1];
        audio
            .render_private(
                AudioBlockMut::new(&mut boundary, 1, ChannelLayout::Mono).expect("boundary"),
            )
            .expect("adopted quantum");
        assert!(audio.report().boundary_quantum_completed);
        let successor = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("new sounding");
        assert_eq!(successor.compiled().len(), 1);
        let successor = successor.compiled()[0].identity;
        assert_eq!(original.table(), audio.audio.renderer.table_id());
        assert_eq!(successor.table(), audio.audio.renderer.table_id());
        assert_ne!(original, successor);
        let MixedCollection::Resumed {
            control,
            mut audio,
            retired,
            offer,
        } = control.collect(audio).expect("adopted rejoin")
        else {
            panic!("healthy adopted owner must resume");
        };
        assert!(matches!(*offer, MixedDrainedOffer::Empty));
        assert_eq!(
            control.control.anchor,
            StreamAnchor::new(SampleTime::new(128), PlanPosition::new(10))
        );
        assert_eq!(
            control.sequence,
            ActivationSequence::INITIAL.next().expect("successor")
        );
        // Identity custody never moved: the audio half still holds the successor.
        assert_eq!(
            audio.audio.compiled_minter.resolve(successor),
            Resolution::Live
        );
        assert_eq!(
            audio.audio.compiled_minter.resolve(original),
            Resolution::Orphan(crate::identity::OrphanCause::SupersededGeneration)
        );
        assert_eq!(
            audio.audio.compiled_minter.live_identities(),
            vec![successor]
        );
        assert!(audio.capsule.events.is_empty());
        assert_eq!(retired.event_count, 1);
        assert_eq!(retired.unconsumed_from, 1);
        assert_eq!(
            retired.anchor,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO)
        );
        let mut later = [0.0_f32; 64];
        audio
            .render_private(AudioBlockMut::new(&mut later, 64, ChannelLayout::Mono).expect("later"))
            .expect("resumed rendering");
        let ended = control.teardown(*audio).expect("resumed teardown");
        assert_eq!(ended.end, MixedCollectionEnd::ResumedTeardown);
        assert_eq!(
            ended
                .sounding
                .compiled()
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![successor]
        );
        assert_eq!(ended.compiled_minted, vec![successor]);
        assert_eq!(
            ended
                .boundary_ended
                .iter()
                .map(|note| note.identity)
                .collect::<Vec<_>>(),
            vec![original]
        );
    }
}

#[test]
fn published_compiled_identities_are_callback_partition_invariant() {
    fn published_pair(compiled_first: bool, partition: &[usize]) -> [(u16, u32); 2] {
        assert_eq!(partition.iter().sum::<usize>(), 256);
        let (prepared, candidate) =
            one_shot_with_boundary_on_at(compiled_first, SampleTime::new(65));
        let (_, mut audio) = prepared
            .arm_one_shot(candidate, &mixed_profile())
            .expect("private arm");
        for &frames in partition {
            let mut samples = vec![0.0_f32; frames];
            audio
                .render_private(
                    AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono)
                        .expect("partition block"),
                )
                .expect("partition render");
        }
        let old = audio.audio.compiled_ended[0]
            .expect("published old note ended at the boundary")
            .identity;
        let sounding = audio
            .audio
            .renderer
            .snapshot_mixed_sounding()
            .expect("successor sounding");
        assert_eq!(sounding.compiled().len(), 1);
        let successor = sounding.compiled()[0].identity;
        assert_eq!(old.table(), audio.audio.renderer.table_id());
        assert_eq!(successor.table(), audio.audio.renderer.table_id());
        assert_ne!(old, successor);
        assert!(audio.report().adopted);
        [
            (old.index(), old.generation()),
            (successor.index(), successor.generation()),
        ]
    }

    let regular = [64; 4];
    let irregular = [7, 63, 90, 1, 95];
    for compiled_first in [true, false] {
        let reference = published_pair(compiled_first, &[256]);
        assert_eq!(published_pair(compiled_first, &regular), reference);
        assert_eq!(published_pair(compiled_first, &[1; 256]), reference);
        assert_eq!(published_pair(compiled_first, &irregular), reference);
    }
}

#[test]
fn private_promotion_refusal_and_terminal_fault_end_the_correct_pair() {
    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &mixed_profile())
        .expect("arm");
    let mut samples = [0.0_f32; 129];
    audio
        .render_private(AudioBlockMut::new(&mut samples, 129, ChannelLayout::Mono).expect("block"))
        .expect("adopt");
    audio.capsule.retired_anchor = None;
    let MixedCollection::Ended(ended) = control.collect(audio).expect("defensive collection")
    else {
        panic!("corrupt promotion must terminate");
    };
    assert_eq!(ended.end, MixedCollectionEnd::PromotionRefused);

    let (prepared, candidate) = one_shot_with_boundary_on(true);
    let restoration = candidate.restoration_count;
    let session = restoration
        .checked_add(EventCount::measured(1))
        .expect("release credit");
    let (control, mut audio) = prepared
        .arm_one_shot(candidate, &profile_with_session_share(session))
        .expect("arm");
    audio.capsule.restoration_count = session;
    // The initial carry and the old quantum, then one frame opening the boundary.
    let mut old_quantum = [0.0_f32; 128];
    audio
        .render_private(
            AudioBlockMut::new(&mut old_quantum, 128, ChannelLayout::Mono).expect("old block"),
        )
        .expect("old quantum");
    let old = audio.audio.compiled_minter.live_identities();
    assert_eq!(old.len(), 1);
    let old = old[0];
    let mut samples = [0.0_f32; 1];
    assert!(
        audio
            .render_private(
                AudioBlockMut::new(&mut samples, 1, ChannelLayout::Mono).expect("block")
            )
            .is_err()
    );
    let MixedCollection::Ended(ended) = control.collect(audio).expect("terminal teardown") else {
        panic!("faulted owner must terminate");
    };
    assert_eq!(ended.end, MixedCollectionEnd::Faulted);
    assert!(!ended.report.boundary_quantum_completed);
    assert!(ended.sounding.compiled().is_empty());
    assert_eq!(
        ended
            .boundary_ended
            .iter()
            .map(|note| note.identity)
            .collect::<Vec<_>>(),
        vec![old]
    );
    // The suffix onset minted as it was charged, then the Session charge faulted
    // before the renderer registered it: minted, not sounding, and not the old note.
    assert_eq!(ended.compiled_minted.len(), 1);
    assert_ne!(ended.compiled_minted[0], old);
}
