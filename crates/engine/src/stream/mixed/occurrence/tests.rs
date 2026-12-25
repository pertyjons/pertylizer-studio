//! Handle, ledger and table tests for the private mixed owner's live occurrences.

use super::{
    super::{
        MixedCollection, MixedIngressOriginId, MixedIngressOutcome, MixedIngressRequest,
        MixedIngressResult, MixedOneShotArmError, MixedOneShotAudio, MixedOneShotControl,
        history_tests,
    },
    CellUse, LiveOccurrenceCell, LiveOccurrenceGeneration, LiveOccurrenceId, MixedHandleRefused,
    MixedOccurrenceState, MixedOnsetSubmitError, MixedReleaseSubmitError, MixedRetireCause,
    MixedRetired,
};
use crate::{
    identity::{NoteIdentity, Resolution},
    ingress::{ExhaustedResource, IngressRefused},
    quantities::{ChannelLayout, EventCount, MidiNote, Velocity},
    render::{AudioBlockMut, EventPayload, NoteEdge},
    time::SampleTime,
};

const ORIGIN: MixedIngressOriginId = MixedIngressOriginId(7);

fn armed(compiled_first: bool) -> (MixedOneShotControl, MixedOneShotAudio) {
    let (prepared, candidate) = history_tests::one_shot_with_boundary_on(compiled_first);
    prepared
        .arm_one_shot(candidate, &history_tests::mixed_profile())
        .expect("private arm")
}

#[test]
fn exhausted_occurrence_cells_do_not_masquerade_as_transient_ring_full() {
    let (mut control, _audio) = armed(true);
    assert!(control.ingress_room() >= 2);
    let width = control.occurrence_ledger.cells.len();
    assert!(width >= 2);
    let last_id = control.last_ingress_id;
    control.occurrence_ledger.cells.fill(CellUse::Exhausted);
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            key(60),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::IdentityExhausted)
    );
    assert_eq!(control.last_ingress_id, last_id);
    assert_eq!(control.ingress_room(), control.ingress_capacity.as_usize());
    assert!(
        control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.terminal_identity_fault,
        Some(super::super::MixedIngressIdentityFault::OccurrenceCells)
    );

    let (mut control, _audio) = armed(true);
    control.occurrence_ledger.cells.fill(CellUse::Exhausted);
    control.occurrence_ledger.cells[0] = CellUse::Free(LiveOccurrenceGeneration::FIRST);
    let held = onset(&mut control, 140, 60);
    assert_eq!(held.cell, LiveOccurrenceCell(0));
    assert!(control.ingress_room() >= 2);
    let held_id = control.last_ingress_id;
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(141),
            key(61),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::IdentityExhausted)
    );
    assert_eq!(control.last_ingress_id, held_id);
    assert!(
        control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(
        control.terminal_identity_fault,
        Some(super::super::MixedIngressIdentityFault::OccurrenceCells)
    );

    let (mut control, _audio) = armed(true);
    control.occurrence_ledger.cells.fill(CellUse::Exhausted);
    control.occurrence_ledger.cells[0] = CellUse::Free(LiveOccurrenceGeneration::FIRST);
    control.occurrence_ledger.cells[1] = CellUse::Free(LiveOccurrenceGeneration::FIRST);
    let held = onset(&mut control, 140, 60);
    assert_eq!(held.cell, LiveOccurrenceCell(0));
    let (_, request) = control
        .submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(141),
            key(61),
            Velocity::FULL,
        )
        .expect("one free cell allows a new occurrence");
    let MixedIngressRequest::Onset { occurrence, .. } = request else {
        panic!("an onset submit returns its onset request");
    };
    assert_eq!(occurrence.cell, LiveOccurrenceCell(1));
}

#[test]
fn exhausted_cells_wait_for_command_room_and_inherited_bend_credit() {
    let (mut control, _audio) = armed(true);
    control.occurrence_ledger.cells.fill(CellUse::Exhausted);
    control.ingress_outstanding = control.ingress_capacity;
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            key(60),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::Full)
    );
    assert!(
        !control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(control.last_ingress_id, None);

    let (mut control, _audio) = armed(true);
    control.occurrence_ledger.cells.fill(CellUse::Exhausted);
    control.bend_scopes[0] = Some(super::super::MixedBendScopeCell {
        scope: super::super::TEST_SCOPE,
        latest: super::super::MixedIngressCommandId(1),
        accepted_nonzero: true,
    });
    control.bend_credits_free = super::super::MixedIngressQueueCount::NONE;
    assert_eq!(
        control.submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(140),
            key(60),
            Velocity::FULL,
        ),
        Err(MixedOnsetSubmitError::BendCredit)
    );
    assert!(
        !control
            .ingress_halt
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(control.last_ingress_id, None);
}

#[test]
fn shallow_ingress_profiles_refuse_arm_and_preserve_both_inputs() {
    for (holds, depth, admitted) in [
        (1, 1, false),
        (1, 2, false),
        (1, 3, true),
        (2, 4, false),
        (2, 5, true),
    ] {
        let original = history_tests::mixed_profile();
        let profile = history_tests::profile_with_ingress_depth(EventCount::measured(depth));
        let (prepared, candidate) = if holds == 1 {
            history_tests::one_shot_with_one_live_hold()
        } else {
            history_tests::one_shot_with_live(
                true,
                crate::quantities::HeldNoteCount::measured(holds),
                EventCount::measured(holds),
            )
        };
        if admitted {
            let (_control, mut audio) = prepared
                .arm_one_shot(candidate, &profile)
                .expect("boundary depth admits the declared holds");
            for index in 0..holds {
                let at = SampleTime::new(100 + u64::from(index) * 300);
                let raw = u8::try_from(60 + index).expect("small key");
                let _identity = audio
                    .offer_test_note_on(at, key(raw), Velocity::FULL)
                    .expect("the next declared hold fits after earlier onsets drain");
                if index + 1 < holds {
                    sustain::render(&mut audio);
                }
            }
            assert_eq!(
                audio.test_ingress.holds_outstanding(),
                EventCount::measured(holds)
            );
        } else {
            let refused = prepared
                .arm_one_shot(candidate, &profile)
                .expect_err("shallow queue cannot withhold bend credits and realize every hold");
            assert_eq!(
                refused.reason,
                MixedOneShotArmError::BendCreditCapacity {
                    capacity: EventCount::measured(depth),
                    holds: EventCount::measured(holds),
                    required: EventCount::measured(2 * holds + 1),
                }
            );
            let _armed = refused
                .owner
                .arm_one_shot(refused.candidate, &original)
                .expect("both inputs survive the refusal");
        }
    }
}

fn key(raw: u8) -> MidiNote {
    MidiNote::new(raw).expect("valid key")
}

fn onset(control: &mut MixedOneShotControl, at: u64, raw: u8) -> LiveOccurrenceId {
    let (_, request) = control
        .submit_onset(
            ORIGIN,
            super::super::TEST_SCOPE,
            SampleTime::new(at),
            key(raw),
            Velocity::FULL,
        )
        .expect("onset and its release place fit");
    let MixedIngressRequest::Onset { occurrence, .. } = request else {
        panic!("an onset submit returns its onset request");
    };
    occurrence
}

fn release(control: &mut MixedOneShotControl, occurrence: LiveOccurrenceId, at: u64) {
    let _submitted = control
        .submit_release(ORIGIN, occurrence, SampleTime::new(at))
        .expect("an open handle's release fits its reserved place");
}

/// Push a request the merger never minted, so it reaches audio's own handle checks.
fn forge(control: &mut MixedOneShotControl, request: MixedIngressRequest) {
    let _command = control
        .submit_ingress(request)
        .expect("forged command fits");
}

/// Serve the command ring on another thread and require zero allocator events.
fn service_without_allocation(audio: MixedOneShotAudio) -> MixedOneShotAudio {
    std::thread::spawn(move || {
        let mut audio = audio;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| audio.service_test_ingress_queue()),
            0,
            "live command service allocated"
        );
        audio
    })
    .join()
    .expect("service thread")
}

fn collect_all(control: &mut MixedOneShotControl) -> Vec<MixedIngressResult> {
    std::iter::from_fn(|| control.collect_ingress_result()).collect()
}

fn outcome_for(
    results: &[MixedIngressResult],
    request: MixedIngressRequest,
) -> MixedIngressOutcome {
    let mut matching = results.iter().filter(|result| result.request == request);
    let result = matching.next().expect("the request has a result");
    assert!(matching.next().is_none(), "one result per request");
    result.outcome
}

fn onset_request(occurrence: LiveOccurrenceId, at: u64, raw: u8) -> MixedIngressRequest {
    MixedIngressRequest::Onset {
        origin: ORIGIN,
        occurrence,
        scope: super::super::TEST_SCOPE,
        at: SampleTime::new(at),
        key: key(raw),
        velocity: Velocity::FULL,
    }
}

fn release_request(occurrence: LiveOccurrenceId, at: u64) -> MixedIngressRequest {
    MixedIngressRequest::Release {
        origin: ORIGIN,
        occurrence,
        at: SampleTime::new(at),
    }
}

/// Note edges still waiting in the registered ingress queue, in queue order.
fn queued_edges(audio: &MixedOneShotAudio) -> Vec<(NoteIdentity, bool)> {
    let mut queue = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio
        .test_ingress
        .copy_queue_for_test(&mut queue)
        .expect("journal copy");
    queue
        .into_iter()
        .take(len)
        .flatten()
        .filter_map(|(event, _)| match event.payload() {
            EventPayload::Note { identity, edge } => {
                Some((identity, matches!(edge, NoteEdge::On { .. })))
            }
            _ => None,
        })
        .collect()
}

/// Check the queue's bend-credit accounting and return its free ordinary units: every
/// live note owns one hold, the marked bend entries match the store's count and fit the
/// budget, and `(len - queued bends) + holds + budget <= capacity`.
fn free_units(audio: &MixedOneShotAudio) -> usize {
    let ingress = &audio.test_ingress;
    let budget = ingress.mixed_bend_budget_for_test();
    let holds = ingress.holds_outstanding().get() as usize;
    assert_eq!(
        audio.audio.live_minter.live_identities_for_test().len(),
        holds,
        "one hold per live note"
    );
    assert_eq!(budget.queued, budget.marked, "bend count: {budget:?}");
    assert!(budget.queued <= budget.budget, "bend budget: {budget:?}");
    let ordinary = ingress.ring_len_for_test() - budget.queued;
    let used = ordinary + holds + budget.budget;
    let capacity = ingress.queue_capacity();
    assert!(used <= capacity, "{used} units exceed capacity {capacity}");
    capacity - used
}

/// With no command in flight, every bend credit is free at the merger, waiting in
/// audio's return counter, or held by an undrained entry. Returns the merger's free
/// credits once it takes the returned ones, without taking them.
fn settled_credits(control: &MixedOneShotControl, audio: &MixedOneShotAudio) -> usize {
    let budget = audio.test_ingress.mixed_bend_budget_for_test();
    let free = control.bend_credits_free.as_usize();
    let returned = control.bend_credit_return.pending().as_usize();
    assert_eq!(
        free + returned + budget.queued,
        budget.budget,
        "credits: {free} free, {returned} returned, {budget:?}"
    );
    free + returned
}

fn accepted(outcome: MixedIngressOutcome) -> NoteIdentity {
    let MixedIngressOutcome::Onset(Ok(identity)) = outcome else {
        panic!("onset must be accepted, got {outcome:?}");
    };
    identity
}

#[test]
fn a_release_submitted_before_its_onset_result_ends_exactly_that_occurrence() {
    for compiled_first in [true, false] {
        let (mut control, audio) = armed(compiled_first);
        let handle = onset(&mut control, 140, 60);
        // No result has been collected or even produced: the release names the handle.
        release(&mut control, handle, 141);
        assert!(control.collect_ingress_result().is_none());
        let audio = service_without_allocation(audio);
        let results = collect_all(&mut control);
        assert_eq!(results.len(), 2);
        let identity = accepted(outcome_for(&results, onset_request(handle, 140, 60)));
        assert_eq!(
            outcome_for(&results, release_request(handle, 141)),
            MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: handle,
                cause: MixedRetireCause::Released(identity),
            }))
        );
        assert_eq!(
            queued_edges(&audio),
            vec![(identity, true), (identity, false)]
        );
        assert_eq!(audio.test_ingress.holds_outstanding(), EventCount::NONE);
        assert!(matches!(
            audio.audio.live_minter.resolve(identity),
            Resolution::Orphan(_)
        ));
        assert!(audio.occurrences.occupied().is_empty());
        assert_eq!(control.occurrence_ledger.held(), 0);
        assert_eq!(control.release_reserved.as_usize(), 0);
    }
}

#[test]
fn a_refused_first_onset_never_releases_an_accepted_same_key_second_onset() {
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    let order = IngressRefused::NonMonotoneStamp {
        time: SampleTime::new(140),
        last: SampleTime::new(150),
    };
    for compiled_first in [true, false] {
        for expected in [hold, order] {
            let (mut control, mut audio) = armed(compiled_first);
            // Every command from the refused onset on is submitted before its service
            // and collection, so the merger knows no result when it names a release.
            let (refused, second, refused_release_at) = if expected == hold {
                // Two live holds: the third onset is refused, then one release
                // returns a hold and the same key's next onset is accepted. The two
                // holders' note-ons drain first: ordinary room is `C - B = 2H`.
                let first = onset(&mut control, 140, 61);
                let _peer = onset(&mut control, 140, 62);
                audio.service_test_ingress_queue();
                let _held = collect_all(&mut control);
                sustain::render(&mut audio);
                let refused = onset(&mut control, 140, 60);
                release(&mut control, first, 140);
                let second = onset(&mut control, 141, 60);
                (refused, second, 141)
            } else {
                let _peer = onset(&mut control, 150, 61);
                let refused = onset(&mut control, 140, 60);
                let second = onset(&mut control, 150, 60);
                (refused, second, 150)
            };
            release(&mut control, refused, refused_release_at);
            let mut audio = service_without_allocation(audio);
            let results = collect_all(&mut control);
            assert_eq!(
                outcome_for(&results, onset_request(refused, 140, 60)),
                MixedIngressOutcome::Onset(Err(expected))
            );
            let second_at = if expected == hold { 141 } else { 150 };
            let identity = accepted(outcome_for(&results, onset_request(second, second_at, 60)));
            assert_eq!(
                outcome_for(&results, release_request(refused, refused_release_at)),
                MixedIngressOutcome::Release(Ok(MixedRetired {
                    occurrence: refused,
                    cause: MixedRetireCause::AfterRefusal(expected),
                }))
            );
            assert_eq!(
                audio.occurrences.released_after_refusal(),
                EventCount::measured(1)
            );
            // The tombstone consumed its release without a queue entry.
            assert!(!queued_edges(&audio).contains(&(identity, false)));
            assert!(
                audio
                    .occurrences
                    .occupied()
                    .contains(&(second, MixedOccurrenceState::Sounding(identity)))
            );
            let mut samples = [0.0_f32; 256];
            audio
                .render_private(
                    AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).expect("block"),
                )
                .expect("mixed render");
            let sounding = audio
                .audio
                .renderer
                .snapshot_mixed_sounding()
                .expect("registry");
            assert!(
                sounding.live().iter().any(|note| note.identity == identity),
                "the second same-key onset must still sound"
            );
            assert_eq!(audio.audio.live_minter.resolve(identity), Resolution::Live);

            // Its own release, and only that, ends it.
            release(&mut control, second, 300);
            audio.service_test_ingress_queue();
            assert_eq!(
                collect_all(&mut control)
                    .into_iter()
                    .map(|result| result.outcome)
                    .collect::<Vec<_>>(),
                vec![MixedIngressOutcome::Release(Ok(MixedRetired {
                    occurrence: second,
                    cause: MixedRetireCause::Released(identity),
                }))]
            );
            assert_eq!(queued_edges(&audio), vec![(identity, false)]);
        }
    }
}

#[test]
fn a_cell_is_reused_only_after_retired_and_a_stale_generation_refuses() {
    let (mut control, audio) = armed(true);
    let first = onset(&mut control, 140, 60);
    release(&mut control, first, 141);
    let mut audio = service_without_allocation(audio);
    // The pair drains, leaving ordinary room for both later onsets.
    sustain::render(&mut audio);
    // Audio has retired the cell, but the merger has not collected `Retired`.
    let unacknowledged = onset(&mut control, 142, 61);
    assert_ne!(unacknowledged.cell, first.cell);
    let results = collect_all(&mut control);
    assert!(matches!(
        outcome_for(&results, release_request(first, 141)),
        MixedIngressOutcome::Release(Ok(MixedRetired { occurrence, .. })) if occurrence == first
    ));
    let reused = onset(&mut control, 143, 60);
    assert_eq!(reused.cell, first.cell);
    assert!(reused.generation > first.generation);
    assert_eq!(
        control.submit_release(ORIGIN, first, SampleTime::new(150)),
        Err(MixedReleaseSubmitError::NotOpen(first))
    );
    audio.service_test_ingress_queue();
    let identity = accepted(outcome_for(
        &collect_all(&mut control),
        onset_request(reused, 143, 60),
    ));

    // Forged commands reach audio's own checks; none changes a cell.
    let free_cell = LiveOccurrenceId {
        cell: LiveOccurrenceCell(2),
        generation: LiveOccurrenceGeneration::FIRST,
    };
    let unissued = LiveOccurrenceId {
        generation: reused.generation.next().expect("next generation"),
        ..reused
    };
    let unknown = LiveOccurrenceId {
        cell: LiveOccurrenceCell(u32::MAX),
        generation: LiveOccurrenceGeneration::FIRST,
    };
    let forged = [
        (
            release_request(first, 150),
            MixedHandleRefused::Stale {
                offered: first.generation,
                current: reused.generation,
            },
        ),
        (
            onset_request(first, 150, 62),
            MixedHandleRefused::Stale {
                offered: first.generation,
                current: reused.generation,
            },
        ),
        (
            onset_request(unissued, 150, 62),
            MixedHandleRefused::Unissued {
                offered: unissued.generation,
                current: reused.generation,
            },
        ),
        (onset_request(reused, 150, 62), MixedHandleRefused::Occupied),
        (release_request(free_cell, 150), MixedHandleRefused::NotOpen),
        (
            release_request(unknown, 150),
            MixedHandleRefused::UnknownCell,
        ),
    ];
    for (request, _) in forged {
        forge(&mut control, request);
    }
    let holds = audio.test_ingress.holds_outstanding();
    let occupied = audio.occurrences.occupied();
    let audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    for (request, refused) in forged {
        assert_eq!(
            outcome_for(&results, request),
            MixedIngressOutcome::Handle(refused)
        );
    }
    assert_eq!(audio.occurrences.occupied(), occupied);
    assert!(occupied.contains(&(reused, MixedOccurrenceState::Sounding(identity))));
    assert_eq!(audio.test_ingress.holds_outstanding(), holds);
    assert_eq!(audio.audio.live_minter.resolve(identity), Resolution::Live);
    assert!(control.occurrence_ledger.is_open(reused));
    assert!(control.occurrence_ledger.is_open(unacknowledged));
}

#[test]
fn a_tombstone_keeps_its_first_refusal_until_its_release() {
    let (mut control, audio) = armed(false);
    let _peer = onset(&mut control, 150, 61);
    let refused = onset(&mut control, 140, 60);
    let mut audio = service_without_allocation(audio);
    let reason = IngressRefused::NonMonotoneStamp {
        time: SampleTime::new(140),
        last: SampleTime::new(150),
    };
    assert_eq!(
        outcome_for(&collect_all(&mut control), onset_request(refused, 140, 60)),
        MixedIngressOutcome::Onset(Err(reason))
    );
    // A second onset under the same handle cannot overwrite the tombstone, even one
    // that ingress would now accept.
    forge(&mut control, onset_request(refused, 160, 60));
    audio.service_test_ingress_queue();
    assert_eq!(
        outcome_for(&collect_all(&mut control), onset_request(refused, 160, 60)),
        MixedIngressOutcome::Handle(MixedHandleRefused::Occupied)
    );
    assert!(
        audio
            .occurrences
            .occupied()
            .contains(&(refused, MixedOccurrenceState::Refused(reason)))
    );
    release(&mut control, refused, 160);
    audio.service_test_ingress_queue();
    assert_eq!(
        outcome_for(&collect_all(&mut control), release_request(refused, 160)),
        MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: refused,
            cause: MixedRetireCause::AfterRefusal(reason),
        }))
    );
}

#[test]
fn an_exhausted_generation_retires_its_cell_for_good() {
    let (mut control, mut audio) = armed(true);
    let last = LiveOccurrenceGeneration(u32::MAX);
    control.occurrence_ledger.cells[0] = CellUse::Free(last);
    audio.occurrences.cells[0] = CellUse::Free(last);
    let handle = onset(&mut control, 140, 60);
    assert_eq!(handle.cell, LiveOccurrenceCell(0));
    assert_eq!(handle.generation, last);
    release(&mut control, handle, 141);
    audio.service_test_ingress_queue();
    let results = collect_all(&mut control);
    assert!(matches!(
        outcome_for(&results, release_request(handle, 141)),
        MixedIngressOutcome::Release(Ok(MixedRetired { occurrence, .. })) if occurrence == handle
    ));
    assert_eq!(control.occurrence_ledger.cells[0], CellUse::Exhausted);
    assert_eq!(audio.occurrences.cells[0], CellUse::Exhausted);
    let next = onset(&mut control, 142, 60);
    assert_eq!(next.cell, LiveOccurrenceCell(1));
    forge(&mut control, onset_request(handle, 143, 61));
    audio.service_test_ingress_queue();
    assert_eq!(
        outcome_for(&collect_all(&mut control), onset_request(handle, 143, 61)),
        MixedIngressOutcome::Handle(MixedHandleRefused::Exhausted)
    );
}

#[test]
fn teardown_classifies_every_held_handle_by_its_audio_state() {
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    let (mut control, audio) = armed(true);
    let first = onset(&mut control, 140, 60);
    let second = onset(&mut control, 140, 61);
    let refused = onset(&mut control, 140, 62);
    let consumed = onset(&mut control, 140, 63);
    release(&mut control, consumed, 141);
    let audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    let first_identity = accepted(outcome_for(&results, onset_request(first, 140, 60)));
    let second_identity = accepted(outcome_for(&results, onset_request(second, 140, 61)));
    assert_eq!(control.occurrence_ledger.held(), 3);
    let MixedCollection::Ended(teardown) = control.collect(audio).expect("collection") else {
        panic!("a pending one-shot owner ends at collection");
    };
    assert_eq!(
        teardown.ingress.occurrences,
        vec![
            (first, MixedOccurrenceState::Sounding(first_identity)),
            (second, MixedOccurrenceState::Sounding(second_identity)),
            (refused, MixedOccurrenceState::Refused(hold)),
        ]
    );
    assert_eq!(
        teardown.ingress.released_after_refusal,
        EventCount::measured(1)
    );
    assert_eq!(teardown.ingress.holds_outstanding, EventCount::measured(2));
}

mod bend;
mod bend_places;
mod controller;
mod panic;
mod sustain;
