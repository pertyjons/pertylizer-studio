//! Channel bend tests for the private mixed owner.
//!
//! Bend behavior tests inspect the registered ingress queue after service: a bend
//! appends one entry per sounding or sustained member at its nominal stamp, and an
//! onset on a bent scope writes its inherited bend right after its note-on. No entry is
//! rewritten or coalesced. Each bend reserves `H` credits and a possibly bent onset one
//! before its command identity is minted. Render tests check live bend resolution;
//! result-ring pressure tests check ordered packet custody without a live member.

use ringbuf::{
    HeapRb,
    traits::{Consumer, Producer, Split},
};
use std::sync::atomic::Ordering;

use super::{
    super::{
        super::{
            MixedCollection, MixedCollectionEnd, MixedIngressCommand, MixedIngressQueueCount,
            MixedOneShotRenderError, MixedPedalSubmitted, OpaqueQueue,
        },
        MixedBendRefused, MixedBendSubmitError, MixedLiveScope, MixedOnsetSubmitError,
        MixedReleaseSubmitError,
    },
    ExhaustedResource, IngressRefused, LiveOccurrenceId, MixedIngressOutcome, MixedIngressRequest,
    MixedIngressResult, MixedOccurrenceState, MixedOneShotAudio, MixedOneShotControl,
    MixedRetireCause, MixedRetired, NoteIdentity, ORIGIN, accepted, collect_all, free_units,
    history_tests, key, outcome_for, release, release_request, service_without_allocation,
    settled_credits,
    sustain::{
        armed_with, holds, onset_in, onset_request_in, pedal, render, scope, sounding, state_of,
    },
};
use crate::{
    ingress::{MixedBendOrigin, ReleaseCause},
    quantities::{Cents, ChannelLayout, EventCount, HeldNoteCount, Velocity},
    render::{AudioBlockMut, EventPayload, NoteEdge},
    time::SampleTime,
};

mod rings;
mod scopes;
use scopes::*;
mod writes;
pub(super) use writes::*;

pub(super) fn cents(value: f32) -> Cents {
    Cents::new(value).expect("valid bend")
}

/// A count of bend credits.
pub(super) fn credits(count: usize) -> MixedIngressQueueCount {
    MixedIngressQueueCount(count)
}

#[test]
fn mixed_service_measures_the_horizon_from_the_current_quantum() {
    for direct_service in [false, true] {
        let (mut control, mut audio) = armed_with(true, 1);
        render(&mut audio);
        let clock = audio.audio.renderer.clock();
        let horizon = history_tests::mixed_profile()
            .limits()
            .events()
            .forward_event_horizon();
        let edge = clock.checked_add(horizon).expect("horizon end");
        let request = control
            .submit_bend(ORIGIN, scope(1, 1), edge, cents(5.0))
            .expect("bend command fits")
            .1;
        let beyond = edge
            .checked_add(crate::time::FrameCount::new(1))
            .expect("next sample");
        let refused = control
            .submit_bend(ORIGIN, scope(1, 1), beyond, cents(10.0))
            .expect("second bend command fits")
            .1;

        if direct_service {
            audio.service_test_ingress_queue();
        } else {
            render(&mut audio);
        }
        let results = collect_all(&mut control);
        assert_eq!(written(outcome_for(&results, request)), vec![]);
        assert_eq!(
            outcome_for(&results, refused),
            MixedIngressOutcome::Bend(Err(MixedBendRefused::Ingress(
                IngressRefused::BeyondHorizon {
                    time: beyond,
                    horizon_end: edge,
                }
            )))
        );
        assert_eq!(audio.test_ingress.counters().beyond_horizon(), 1);
    }
}

#[test]
fn tombstones_and_released_occurrences_are_not_bent() {
    let hold = IngressRefused::Dropped {
        resource: ExhaustedResource::Hold,
    };
    let s = scope(1, 1);
    let (mut control, audio) = armed_with(true, 1);
    let held = onset_in(&mut control, s, 100, 60);
    let refused = onset_in(&mut control, s, 100, 61);
    let first = bend_at(&mut control, s, 110, 20.0);
    release(&mut control, held, 111);
    let second = bend_at(&mut control, s, 112, 35.0);
    let mut audio = service_without_allocation(audio);
    let mut results = collect_all(&mut control);
    let iheld = accepted(outcome_for(&results, onset_request_in(held, s, 100, 60)));
    assert_eq!(
        outcome_for(&results, onset_request_in(refused, s, 100, 61)),
        MixedIngressOutcome::Onset(Err(hold))
    );
    assert_eq!(written(outcome_for(&results, first)), vec![held]);
    // The released note and the refusal tombstone are not members; the released note's
    // queued bend keeps its value and stamp ahead of its note-off.
    assert_eq!(written(outcome_for(&results, second)), vec![]);
    assert_eq!(
        entries(&audio),
        vec![
            Entry::On(iheld, 100),
            Entry::Bend(iheld, 20.0, 110),
            Entry::Off(iheld, 111),
        ]
    );
    // One hold leaves two ordinary units, which the note-on and note-off still take.
    render(&mut audio);
    let reused = onset_in(&mut control, s, 113, 60);
    audio = service_without_allocation(audio);
    results.extend(collect_all(&mut control));
    let ireused = accepted(outcome_for(&results, onset_request_in(reused, s, 113, 60)));
    assert_ne!(ireused, iheld);

    let (_, panic) = control
        .submit_panic(ORIGIN, SampleTime::new(120))
        .expect("protected place");
    let third = bend_at(&mut control, s, 121, 50.0);
    release(&mut control, reused, 130);
    release(&mut control, refused, 131);
    audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    assert!(matches!(
        outcome_for(&results, panic),
        MixedIngressOutcome::Panic(Ok(_))
    ));
    // The Panic tombstone is not a member either.
    assert_eq!(written(outcome_for(&results, third)), vec![]);
    assert_eq!(
        outcome_for(&results, release_request(reused, 130)),
        MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: reused,
            cause: MixedRetireCause::AfterPanic(ireused),
        }))
    );
    assert_eq!(
        outcome_for(&results, release_request(refused, 131)),
        MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: refused,
            cause: MixedRetireCause::AfterRefusal(hold),
        }))
    );
    assert_eq!(
        entries(&audio),
        vec![
            Entry::On(ireused, 113),
            Entry::Bend(ireused, 35.0, 113),
            Entry::Group(ReleaseCause::Panic, vec![ireused]),
        ]
    );
    assert_eq!(audio.occurrences.bend_of(s), cents(50.0));
    assert!(audio.occurrences.occupied().is_empty());
    render(&mut audio);
    assert_eq!(orphans(&audio), 0);
}
